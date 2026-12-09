use crate::snow::{Obstacle, Rect, Scene, Stack};

const TILE: i32 = 32;

pub struct Visibility {
    rows: Vec<(usize, usize)>,
    spans: Vec<(i32, i32)>,
    edges: Vec<i32>,
    scratch: Vec<(i32, i32)>,
    pub open_pixels: usize,
}

impl Visibility {
    pub fn new(width: i32, height: i32) -> Self {
        Self {
            rows: vec![(0, 0); height as usize], spans: Vec::new(), edges: Vec::new(),
            scratch: Vec::new(), open_pixels: (width*height) as usize,
        }
    }

    pub fn update(&mut self, width: i32, obstacles: &[Obstacle]) {
        self.open_pixels = 0;
        let height = self.rows.len() as i32;
        self.edges.clear();
        self.edges.extend([0, height]);
        for obstacle in obstacles { obstacle.scan_edges(height,&mut self.edges); }
        self.edges.sort_unstable();
        self.edges.dedup();
        self.spans.clear();
        for pair in self.edges.windows(2) {
            let (top, bottom) = (pair[0], pair[1]);
            self.scratch.clear();
            self.scratch.extend(obstacles.iter().filter_map(|o|o.span(top))
                .map(|(left,right)|(left.max(0),right.min(width))));
            self.scratch.sort_unstable();
            let start = self.spans.len();
            for &(left,right) in &self.scratch {
                if right <= left { continue; }
                if self.spans.len()>start && left<=self.spans.last().unwrap().1 {
                    if let Some(span) = self.spans.last_mut() { span.1 = span.1.max(right); }
                } else {
                    self.spans.push((left,right));
                }
            }
            let end = self.spans.len();
            self.rows[top as usize..bottom as usize].fill((start,end));
            let closed = self.spans[start..end].iter().map(|&(l,r)|r-l).sum::<i32>();
            self.open_pixels += ((width-closed)*(bottom-top)) as usize;
        }
    }

    fn hidden(&self, x: i32, y: i32) -> bool {
        let (start,end) = self.rows[y as usize];
        self.spans[start..end].iter().any(|&(l,r)|x>=l && x<r)
    }

    fn hides(&self,x: f32,y: f32,radius: f32) -> bool {
        let top = ((y-radius).floor() as i32).max(0);
        let bottom = ((y+radius).ceil() as i32).min(self.rows.len() as i32-1);
        if bottom<top { return true; }
        let (start,end) = self.rows[top as usize];
        if start==end || self.rows[bottom as usize]!=(start,end) { return false; }
        let left = (x-radius).floor() as i32;
        let right = (x+radius).ceil() as i32+1;
        self.spans[start..end].iter().any(|&(l,r)|left>=l && right<=r)
    }
}

pub struct Damage {
    width: i32,
    height: i32,
    columns: i32,
    dirty: Vec<bool>,
    tiles: Vec<usize>,
    previous: Option<Rect>,
    current: Option<Rect>,
}

impl Damage {
    pub fn new(width: i32, height: i32) -> Self {
        let columns = (width+TILE-1)/TILE;
        let rows = (height+TILE-1)/TILE;
        Self { width,height,columns,dirty:vec![false;(columns*rows) as usize],
               tiles:Vec::with_capacity((columns*rows) as usize),previous:None,current:None }
    }

    fn bounds(&self) -> Rect { Rect::new(0,0,self.width,self.height) }

    pub fn begin(&mut self, pixels: &mut [u32]) {
        for i in self.tiles.drain(..) {
            self.dirty[i] = false;
            let x = i as i32 % self.columns * TILE;
            let y = i as i32 / self.columns * TILE;
            let right = (x+TILE).min(self.width);
            for row in y..(y+TILE).min(self.height) {
                pixels[(row*self.width+x) as usize..(row*self.width+right) as usize].fill(0);
            }
        }
        self.previous = self.current.take();
    }

    fn mark(&mut self, rect: Rect) {
        let rect = rect.intersect(self.bounds());
        if !rect.valid() { return; }
        self.current = Some(self.current.map_or(rect,|prev|union(prev,rect)));
        for y in rect.y0/TILE..=(rect.y1-1)/TILE {
            for x in rect.x0/TILE..=(rect.x1-1)/TILE {
                let i = (y*self.columns+x) as usize;
                if !self.dirty[i] {
                    self.dirty[i] = true;
                    self.tiles.push(i);
                }
            }
        }
    }

    pub fn changed(&self) -> Option<Rect> {
        match (self.previous,self.current) {
            (Some(a),Some(b)) => Some(union(a,b)),
            (rect,None)|(None,rect) => rect,
        }
    }
}

fn union(a: Rect,b: Rect) -> Rect {
    Rect::new(a.x0.min(b.x0),a.y0.min(b.y0),a.x1.max(b.x1),a.y1.max(b.y1))
}

pub struct Canvas<'a> {
    pub pixels: &'a mut [u32],
    pub damage: &'a mut Damage,
    pub visibility: &'a Visibility,
}

type Color = [u8; 3];

impl Canvas<'_> {
    fn pixel(&mut self,x: i32,y: i32,color: Color,opacity: u8) {
        if opacity == 0 || self.visibility.hidden(x,y) { return; }
        let p = &mut self.pixels[(y*self.damage.width+x) as usize];
        let a = opacity as u32;
        let inv = 255-a;
        let r = (color[0] as u32*a+((*p>>16)&255)*inv+127)/255;
        let g = (color[1] as u32*a+((*p>>8)&255)*inv+127)/255;
        let b = (color[2] as u32*a+(*p&255)*inv+127)/255;
        let alpha = a+((*p>>24)*inv+127)/255;
        *p = (alpha<<24)|(r<<16)|(g<<8)|b;
    }

    fn mark(&mut self, rect: Rect) -> Rect {
        let rect = rect.intersect(self.damage.bounds());
        self.damage.mark(rect);
        rect
    }

    pub fn rect(&mut self,rect: Rect,color: Color,alpha: u8) {
        let rect = self.mark(rect);
        for y in rect.y0..rect.y1 {
            for x in rect.x0..rect.x1 { self.pixel(x,y,color,alpha); }
        }
    }

    pub fn shape(&mut self,obstacle: Obstacle,clip: Rect,color: Color,alpha: u8) {
        let rect = self.mark(obstacle.rect.intersect(clip));
        for y in rect.y0..rect.y1 {
            if let Some((left,right)) = obstacle.span(y) {
                for x in left.max(rect.x0)..right.min(rect.x1) { self.pixel(x,y,color,alpha); }
            }
        }
    }

    pub fn oval(&mut self,x: f32,y: f32,rx: f32,ry: f32,color: Color,alpha: u8) {
        let rect = self.mark(Rect::new((x-rx-1.0).floor() as i32,(y-ry-1.0).floor() as i32,
                                       (x+rx+1.0).ceil() as i32,(y+ry+1.0).ceil() as i32));
        let feather = rx.min(ry).max(0.65);
        for iy in rect.y0..rect.y1 {
            let dy = (iy as f32+0.5-y)/ry;
            for ix in rect.x0..rect.x1 {
                let dx = (ix as f32+0.5-x)/rx;
                let w = ((1.0-(dx*dx+dy*dy).sqrt())*feather+0.51).clamp(0.0,1.0);
                self.pixel(ix,iy,color,(w*alpha as f32) as u8);
            }
        }
    }

    pub fn line(&mut self,a: (f32,f32),b: (f32,f32),width: f32,color: Color,alpha: u8) {
        let radius = width/2.0;
        let rect = self.mark(Rect::new((a.0.min(b.0)-radius-1.0).floor() as i32,
                                       (a.1.min(b.1)-radius-1.0).floor() as i32,
                                       (a.0.max(b.0)+radius+1.0).ceil() as i32,
                                       (a.1.max(b.1)+radius+1.0).ceil() as i32));
        let (dx,dy) = (b.0-a.0,b.1-a.1);
        let length = (dx*dx+dy*dy).max(0.001);
        for y in rect.y0..rect.y1 {
            for x in rect.x0..rect.x1 {
                let (px,py) = (x as f32+0.5-a.0,y as f32+0.5-a.1);
                let t = ((px*dx+py*dy)/length).clamp(0.0,1.0);
                let distance = ((px-dx*t).powi(2)+(py-dy*t).powi(2)).sqrt();
                let w = (radius+0.5-distance).clamp(0.0,1.0);
                self.pixel(x,y,color,(w*alpha as f32) as u8);
            }
        }
    }

    fn sphere(&mut self,x: f32,y: f32,r: f32) {
        let rect = self.mark(Rect::new((x-r-1.0) as i32,(y-r-1.0) as i32,
                                       (x+r+2.0) as i32,(y+r+2.0) as i32));
        for iy in rect.y0..rect.y1 {
            let dy = (iy as f32+0.5-y)/r;
            for ix in rect.x0..rect.x1 {
                let dx = (ix as f32+0.5-x)/r;
                let len = dx*dx+dy*dy;
                let alpha = ((1.0-len.sqrt())*r+0.5).clamp(0.0,1.0);
                if alpha == 0.0 { continue; }
                let nz = (1.0-len).max(0.0).sqrt();
                let light = (-dx*0.41-dy*0.54+nz*0.79).max(0.0);
                let grain = ((ix.wrapping_mul(17)^iy.wrapping_mul(67))&7) as f32*0.51;
                let c = [(139.0+110.0*light+grain) as u8,(171.0+80.0*light+grain) as u8,
                         (198.0+55.0*light+grain) as u8];
                self.pixel(ix,iy,c,(alpha*255.0) as u8);
            }
        }
    }
}

pub fn snow(canvas: &mut Canvas<'_>, scene: &Scene) {
    for (index,bank) in scene.banks.iter().enumerate() {
        let visible_height = bank.levels[bank.exposed_indices()].iter().copied().fold(0.0_f32,f32::max);
        if visible_height < 0.55 { continue; }
        let tracks = bank.track_cells();
        let (left,right) = bank.exposed_limits();
        let box_rect = canvas.mark(Rect::new(
            left,bank.y-visible_height.ceil() as i32-2,right,bank.y+bank.corner_depth(),
        ));
        for x in box_rect.x0..box_rect.x1 {
            let coordinate = (x-bank.left) as f32/6.0;
            let i = (coordinate as usize).min(bank.levels.len()-1);
            if !bank.exposed(i) || bank.levels[i]<0.32 { continue; }
            let next = (i+1).min(bank.levels.len()-1);
            let right = if bank.exposed(next) { bank.levels[next] } else { 0.0 };
            let f = coordinate.fract();
            let height = bank.levels[i]*(1.0-f)+right*f;
            let taper = ((x-bank.left).min(bank.right-1-x) as f32/7.0).clamp(0.08,1.0);
            let raw_depth = height*taper+(((x*13+index as i32*83)&15)-8) as f32*0.043;
            let (depth,shadow) = if tracks.is_empty() { (raw_depth,0.0) } else {
                let trace = (tracks[i] as f32*(1.0-f)+tracks[next] as f32*f)/255.0;
                (raw_depth-raw_depth.clamp(0.0,9.0)*trace*0.42,trace*9.0)
            };
            let red = 252.0-shadow;
            let green = 254.0-shadow*0.68;
            let base = bank.top(x as f32+0.5);
            let surface = base-depth;
            let end = (base.ceil() as i32).min(box_rect.y1);
            for y in (surface.floor() as i32).max(box_rect.y0)..end {
                let top = y as f32+1.0-surface;
                let shade = (top/depth.max(1.0)).clamp(0.0,1.0);
                let c = [(red-48.0*shade*shade) as u8,(green-29.0*shade*shade) as u8,
                         (255.0-11.0*shade*shade) as u8];
                let coverage = top.min(base-y as f32).clamp(0.0,1.0);
                canvas.pixel(x,y,c,(coverage*(249.0-24.0*shade)) as u8);
            }
        }
    }
    for (left,right) in scene.garlands() {
        draw_garland(canvas,left,right,scene.clock);
    }
    for stack in &scene.stacks {
        draw_stack(canvas,stack,scene.gust,scene.clock);
    }
    if let Some(plow) = &scene.plow
        && let Some(bank) = scene.banks.iter().find(|bank|bank.id==plow.bank)
        && plow.x > bank.left as f32-12.0 && plow.x < bank.right as f32+13.0
    {
        draw_plow(canvas,plow.x,bank.top(plow.x),scene.clock);
    }
    for chunk in &scene.chunks {
        if chunk.radius >= 2.4 { canvas.sphere(chunk.x,chunk.y,chunk.radius); }
        else { canvas.oval(chunk.x,chunk.y,chunk.radius,chunk.radius,[221,240,255],207); }
    }
    for flake in &scene.flakes {
        let x = flake.x;
        let y = flake.y;
        let radius = flake.size;
        if x < -5.0 || x >= scene.width as f32+5.0 || y < -5.0 || y >= scene.height as f32+5.0 {
            continue;
        }
        if canvas.visibility.hides(x,y,radius*1.52+1.25) { continue; }
        let a = flake.alpha;
        if radius > 2.5 {
            let width = radius*0.43;
            canvas.oval(x,y,radius*1.52,radius*1.52,[200,227,255],a/7);
            for angle in [flake.phase,flake.phase+1.047_197_6,flake.phase+2.094_395_2] {
                let (sin,cos) = angle.sin_cos();
                canvas.line((x-cos*radius,y-sin*radius),(x+cos*radius,y+sin*radius),
                            width,[226,244,255],a);
            }
            canvas.oval(x,y,0.82,0.82,[255,255,255],a);
        } else {
            let color = if radius>1.3 { [231,244,255] } else { [195,221,247] };
            canvas.oval(x,y,radius,radius*0.91,color,a);
        }
    }
}

fn draw_garland(canvas: &mut Canvas<'_>,left: (f32,f32),right: (f32,f32),clock: f32) {
    let length = right.0-left.0;
    let sag = (length*0.115).clamp(4.0,18.0);
    let at = |t: f32| (left.0+length*t,left.1+(right.1-left.1)*t+4.0*sag*t*(1.0-t));
    let segments = ((length/12.0).ceil() as usize).clamp(4,16);
    for i in 0..segments {
        canvas.line(at(i as f32/segments as f32),at((i+1) as f32/segments as f32),
                    1.65,[47,50,45],245);
    }
    let bulbs = ((length/16.0).round() as usize).clamp(3,10);
    let colors = [[255,183,91],[255,126,77],[255,219,128]];
    for i in 0..bulbs {
        let t = (i+1) as f32/(bulbs+1) as f32;
        let (x,y) = at(t);
        let color = colors[i%colors.len()];
        let glow = (76.0+(clock*1.8+i as f32*1.1).sin()*16.0) as u8;
        canvas.oval(x,y+3.1,5.3,5.3,color,glow);
        canvas.line((x,y),(x,y+2.7),1.2,[65,55,43],250);
        canvas.oval(x,y+3.7,1.9,2.4,color,253);
        canvas.oval(x-0.42,y+3.0,0.65,0.74,[255,246,209],247);
    }
}

fn draw_stack(canvas: &mut Canvas<'_>, stack: &Stack, gust: f32, time: f32) {
    let x = stack.x;
    let figures: [Option<(f32,f32,f32)>;3] = {
        let mut entries = [None;3];
        for (i,sphere) in stack.circles().enumerate() { entries[i] = Some(sphere); }
        entries
    };
    if !stack.held {
        let r = stack.radii[0];
        canvas.oval(x+1.0,stack.y-1.6,r*1.10,(r*0.15).max(1.1),[52,88,123],100);
    }
    if let (Some((_,y,r)),Some(_)) = (figures[1],figures[2]) {
        for direction in [-1.0,1.0] {
            let elbow = (x+direction*r*1.42,y-r*0.40);
            let wrist = (x+direction*r*1.90,y-r*0.89);
            canvas.line((x+direction*r*0.65,y+0.5),elbow,2.4,[79,48,36],255);
            canvas.line(elbow,wrist,2.0,[117,71,48],255);
            canvas.line(wrist,(wrist.0-direction*r*0.12,wrist.1-r*0.38),1.25,[136,84,55],255);
            canvas.line(wrist,(wrist.0+direction*r*0.30,wrist.1-r*0.08),1.1,[132,81,54],255);
        }
    }
    for (x,y,r) in figures.into_iter().flatten() { canvas.sphere(x,y,r); }
    if let (Some((_,body,r)),Some((_,head,hr))) = (figures[1],figures[2]) {
        for t in [-0.16,0.23,0.61] {
            canvas.oval(x+r*0.05,body+t*r,r*0.115,r*0.107,[38,48,57],245);
            canvas.oval(x-r*0.006,body+t*r-r*0.046,r*0.033,r*0.034,[153,164,166],215);
        }
        let scarf_y = head+hr*0.84;
        let billow = if gust==0.0 {0.0} else {
            hr*(gust/95.0)*(0.63+0.19*(time*9.0).sin())
        };
        let raised = billow.abs()*0.32;
        canvas.oval(x+0.7,scarf_y,hr*0.86,hr*0.235,[155,31,55],252);
        canvas.line((x-hr*0.76,scarf_y-1.0),(x+hr*0.68,scarf_y-1.0),1.75,[245,81,92],230);
        canvas.line((x+hr*0.48,scarf_y),(x+hr*0.95+billow,scarf_y+hr*0.90-raised),
                    hr*0.38,[174,35,57],255);
        canvas.line((x+hr*0.63+billow*0.35,scarf_y+hr*0.31-raised*0.35),
                    (x+hr*0.91+billow,scarf_y+hr*0.84-raised),1.0,[249,118,107],241);
        for side in [-1.0,1.0] {
            canvas.oval(x+hr*0.29*side,head-hr*0.18,hr*0.11,hr*0.12,[30,41,49],251);
            canvas.oval(x+hr*0.29*side-0.4,head-hr*0.27,0.48,0.48,[229,243,255],235);
        }
        canvas.line((x-0.3,head+hr*0.20),(x+hr*0.56,head+hr*0.25),hr*0.28,[200,78,32],250);
        canvas.line((x,head+hr*0.13),(x+hr*0.73,head+hr*0.21),hr*0.14,[255,153,67],254);
        for i in -2..=2 {
            let f = i as f32/2.0;
            canvas.oval(x+f*hr*0.33,head+hr*(0.62-f.abs()*0.13),0.72,0.57,[54,60,66],230);
        }
        let brim = head-hr*0.70;
        canvas.line((x-hr*0.48,brim-hr*0.43),(x+hr*0.45,brim-hr*0.50),
                    hr*0.57,[30,43,59],255);
        canvas.line((x-hr*0.61,brim-hr*0.15),(x+hr*0.53,brim-hr*0.22),
                    hr*0.22,[153,34,58],255);
        canvas.line((x-hr*0.94,brim+1.0),(x+hr*0.92,brim-1.0),
                    hr*0.23,[25,38,53],255);
    }
}

fn draw_plow(canvas: &mut Canvas<'_>,x: f32,y: f32,time: f32) {
    let x0 = x as i32;
    let bottom = y.round() as i32;
    canvas.oval(x+4.0,y-1.4,23.0,2.35,[49,79,107],113);
    canvas.line((x-16.5,y-4.8),(x+12.0,y-4.8),7.6,[38,47,63],255);
    for d in [-14.0,-7.0,0.0,7.0,12.0] {
        canvas.oval(x+d,y-4.75,2.65,2.65,[96,116,132],255);
        canvas.oval(x+d,y-4.55,0.94,0.94,[45,55,72],255);
    }
    canvas.rect(Rect::new(x0-17,bottom-14,x0+16,bottom-7),[166,44,55],255);
    canvas.rect(Rect::new(x0-15,bottom-15,x0+16,bottom-12),[240,79,87],255);
    canvas.rect(Rect::new(x0-8,bottom-24,x0+6,bottom-14),[184,49,61],255);
    canvas.rect(Rect::new(x0-6,bottom-23,x0+4,bottom-16),[57,106,131],255);
    canvas.line((x-5.0,y-22.0),(x+2.4,y-22.0),1.45,[165,225,249],252);
    canvas.line((x-10.0,y-24.5),(x+7.0,y-24.5),1.9,[242,107,105],255);
    canvas.line((x+13.0,y-7.5),(x+21.0,y-7.0),2.1,[78,90,104],255);
    canvas.line((x+19.5,y-11.0),(x+25.0,y-3.2),3.7,[215,153,55],255);
    canvas.line((x+20.1,y-10.6),(x+24.9,y-4.0),1.25,[255,205,89],255);
    canvas.oval(x+15.0,y-12.0,2.2,1.65,[255,230,167],248);
    canvas.oval(x+1.4,y-26.2,2.2,1.50,[255,167,61],255);
    let pulse = ((time*7.0).sin()*0.5+0.5)*93.0;
    canvas.oval(x+1.4,y-26.2,5.6,4.0,[255,192,90],pulse as u8);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snow::Ledge;

    #[test]
    fn window_mask_clips_and_old_pixels_are_cleared() {
        let (width,height) = (80,64);
        let mut pixels = vec![0;(width*height) as usize];
        let mut damage = Damage::new(width,height);
        let mut visibility = Visibility::new(width,height);
        let window = Obstacle::new(2,Rect::new(30,10,75,60),Ledge::Window);
        visibility.update(width,&[window]);
        let mut canvas = Canvas{pixels:&mut pixels,damage:&mut damage,visibility:&visibility};
        canvas.oval(30.0,33.0,13.0,13.0,[225,244,255],170);
        assert_ne!(pixels[(33*width+27) as usize],0);
        assert_eq!(pixels[(33*width+33) as usize],0);
        damage.begin(&mut pixels);
        assert!(pixels.iter().all(|&pixel|pixel==0));
        assert!(damage.changed().is_some());
        damage.begin(&mut pixels);
        assert!(damage.changed().is_none());
    }

    #[test]
    fn rounded_window_mask_preserves_the_visible_corners() {
        let (width,height) = (48,40);
        let mut pixels = vec![0;(width*height) as usize];
        let mut damage = Damage::new(width,height);
        let mut visibility = Visibility::new(width,height);
        let frame = Rect::new(9,8,36,32);
        visibility.update(width,&[Obstacle::new(9,frame,Ledge::Window).rounded(8)]);
        let mut canvas = Canvas{pixels:&mut pixels,damage:&mut damage,visibility:&visibility};
        canvas.rect(frame,[230,242,255],255);
        assert_ne!(pixels[(8*width+9) as usize],0);
        assert_ne!(pixels[(31*width+35) as usize],0);
        assert_eq!(pixels[(8*width+23) as usize],0);
        assert_eq!(pixels[(19*width+9) as usize],0);
    }
}
