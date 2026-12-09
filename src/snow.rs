use std::mem;
use crate::settings::Effects;

const CELL: i32 = 6;
const MAX_STACKS: usize = 14;
const MAX_DEBRIS: usize = 64;
const SWEEP_DELAY: f32 = 100.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl Rect {
    pub fn new(x0: i32, y0: i32, x1: i32, y1: i32) -> Self {
        Self { x0, y0, x1, y1 }
    }

    pub fn width(self) -> i32 { self.x1 - self.x0 }
    pub fn height(self) -> i32 { self.y1 - self.y0 }
    pub fn valid(self) -> bool { self.x1 > self.x0 && self.y1 > self.y0 }

    pub fn intersect(self, other: Self) -> Self {
        Self::new(self.x0.max(other.x0), self.y0.max(other.y0),
                  self.x1.min(other.x1), self.y1.min(other.y1))
    }

    pub fn contains(self, x: i32, y: i32) -> bool {
        x >= self.x0 && x < self.x1 && y >= self.y0 && y < self.y1
    }

    pub fn offset(self, x: i32, y: i32) -> Self {
        Self::new(self.x0+x, self.y0+y, self.x1+x, self.y1+y)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ledge { Window, Taskbar, Ground }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Obstacle {
    pub id: usize,
    pub rect: Rect,
    pub kind: Ledge,
    radius: i32,
}

impl Obstacle {
    pub fn new(id: usize, rect: Rect, kind: Ledge) -> Self {
        Self { id, rect, kind, radius:0 }
    }

    pub fn rounded(mut self, radius: i32) -> Self {
        self.radius = radius.clamp(0, (self.rect.width().min(self.rect.height())/2).clamp(0,64));
        self
    }

    pub fn offset(self, x: i32, y: i32) -> Self {
        Self { rect:self.rect.offset(x,y), ..self }
    }

    pub fn scan_edges(self, height: i32, edges: &mut Vec<i32>) {
        let Rect {y0,y1,..} = self.rect;
        if y1<=0 || y0>=height { return; }
        edges.extend([y0.clamp(0,height),y1.clamp(0,height)]);
        if self.radius>0 {
            edges.extend((y0+1).max(0)..=(y0+self.radius).min(height));
            edges.extend((y1-self.radius).max(0)..y1.min(height));
        }
    }

    pub fn span(self, y: i32) -> Option<(i32,i32)> {
        if y<self.rect.y0 || y>=self.rect.y1 { return None; }
        let row = (y-self.rect.y0).min(self.rect.y1-1-y);
        let inset = if row<self.radius {
            (self.inset(row as f32+0.5)-0.5).ceil() as i32
        } else { 0 };
        Some((self.rect.x0+inset,self.rect.x1-inset))
    }

    pub fn contains(self, x: i32, y: i32) -> bool {
        self.rect.contains(x,y) && (self.radius==0
            || self.span(y).is_some_and(|(left,right)|x>=left && x<right))
    }

    fn inset(self, distance: f32) -> f32 {
        let r = self.radius as f32;
        let d = (r-distance).clamp(0.0,r);
        r-(r*r-d*d).max(0.0).sqrt()
    }

    pub fn top(self, x: f32) -> f32 {
        let distance = (x-self.rect.x0 as f32).min(self.rect.x1 as f32-x);
        let inset = if distance<self.radius as f32 { self.inset(distance) } else {0.0};
        self.rect.y0 as f32+inset
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Pointer {
    pub x: f32,
    pub y: f32,
    pub dx: f32,
    pub dy: f32,
    pub visible: bool,
    pub down: bool,
    pub press: bool,
    pub release: bool,
}

#[derive(Clone)]
pub struct Bank {
    pub id: usize,
    pub left: i32,
    pub right: i32,
    pub y: i32,
    pub kind: Ledge,
    shape: Obstacle,
    pub levels: Vec<f32>,
    exposed: Vec<bool>,
    exposed_bounds: (usize,usize),
    tracks: Vec<u8>,
    idle: f32,
    activity: f32,
}

impl Bank {
    fn new(obstacle: Obstacle, width: i32) -> Self {
        let rect = obstacle.rect;
        let left = rect.x0.max(0);
        let right = rect.x1.min(width);
        let len = ((right-left).max(1) as usize).div_ceil(CELL as usize);
        Self {
            id: obstacle.id, left, right, y: rect.y0, kind: obstacle.kind, shape:obstacle,
            levels: vec![0.0; len], exposed: vec![false; len], exposed_bounds:(0,0), tracks: Vec::new(),
            idle: 0.0, activity: 0.0,
        }
    }

    pub fn x(&self, index: usize) -> f32 { (self.left + index as i32*CELL + CELL/2) as f32 }
    pub fn exposed(&self, index: usize) -> bool { self.exposed[index] }

    pub fn exposed_indices(&self) -> std::ops::Range<usize> {
        self.exposed_bounds.0..self.exposed_bounds.1
    }

    pub fn exposed_limits(&self) -> (i32,i32) {
        let (start,end) = self.exposed_bounds;
        (self.left+start as i32*CELL,(self.left+end as i32*CELL).min(self.right))
    }

    pub fn top(&self, x: f32) -> f32 { self.shape.top(x) }

    pub fn corner_depth(&self) -> i32 { self.shape.radius }

    pub fn track_cells(&self) -> &[u8] { &self.tracks }

    fn index(&self, x: f32) -> usize {
        (((x as i32-self.left).max(0)/CELL) as usize).min(self.levels.len()-1)
    }

    fn max_depth(&self) -> f32 {
        match self.kind { Ledge::Window => 16.0, Ledge::Taskbar => 18.0, Ledge::Ground => 21.0 }
    }

    pub fn depth(&self, x: f32) -> f32 {
        if self.supports(x) { self.levels[self.index(x)] } else { 0.0 }
    }

    fn supports(&self, x: f32) -> bool {
        x>=self.left as f32 && x<self.right as f32 && self.exposed(self.index(x))
    }

    fn mark_track(&mut self, x: f32, radius: f32, strength: u8) {
        if !self.supports(x) || self.depth(x)<1.25 { return; }
        if self.tracks.is_empty() { self.tracks.resize(self.levels.len(),0); }
        let begin = self.index(x-radius);
        let end = self.index(x+radius);
        for i in begin..=end {
            if self.exposed(i) && self.levels[i]>1.05 {
                let edge = (1.0-(self.x(i)-x).abs()/(radius+CELL as f32*0.5)).clamp(0.0,1.0);
                let ink = (strength as f32*edge) as u8;
                self.tracks[i] = self.tracks[i].max(ink);
            }
        }
    }

    fn age_tracks(&mut self) {
        let mut active = false;
        for value in &mut self.tracks {
            *value = value.saturating_sub(7);
            active |= *value!=0;
        }
        if !active { self.tracks.clear(); }
    }

    fn deposit(&mut self, x: f32, amount: f32) {
        let i = self.index(x);
        let max = self.max_depth();
        for (j, weight) in [(i, 1.0), (i.saturating_sub(1), 0.28), ((i+1).min(self.levels.len()-1), 0.28)] {
            if self.exposed[j] {
                self.levels[j] = (self.levels[j]+amount*weight).min(max);
                if let Some(track) = self.tracks.get_mut(j) {
                    *track = track.saturating_sub((amount*weight*17.0) as u8);
                }
            }
        }
    }

    fn remove(&mut self, x: f32, radius: f32, maximum: f32) -> f32 {
        if x+radius < self.left as f32 || x-radius >= self.right as f32 { return 0.0; }
        let begin = self.index(x-radius);
        let end = self.index(x+radius);
        let mut removed = 0.0;
        for i in begin..=end {
            if self.exposed(i) {
                let amount = self.levels[i].min(maximum);
                self.levels[i] -= amount;
                if let Some(track) = self.tracks.get_mut(i) {
                    *track = track.saturating_sub((amount*21.0) as u8);
                }
                removed += amount;
            }
        }
        if removed > 0.0 { self.idle = 0.0; }
        removed
    }
}

#[derive(Clone, Copy)]
pub struct Flake {
    pub x: f32,
    pub y: f32,
    pub size: f32,
    pub alpha: u8,
    pub phase: f32,
    drift: f32,
    speed: f32,
}

#[derive(Clone, Copy)]
pub struct Chunk {
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    vx: f32,
    vy: f32,
    life: f32,
    mass: f32,
}

#[derive(Clone)]
pub struct Stack {
    pub x: f32,
    pub y: f32,
    pub radii: [f32; 3],
    pub count: usize,
    pub held: bool,
    thrown: bool,
    vx: f32,
    vy: f32,
    support: usize,
}

impl Stack {
    fn ball(x: f32, bottom: f32, radius: f32, held: bool) -> Self {
        Self { x, y: bottom, radii: [radius, 0.0, 0.0], count: 1, held, thrown:false,
               vx: 0.0, vy: 0.0, support: 0 }
    }

    pub fn circles(&self) -> impl Iterator<Item = (f32, f32, f32)> + '_ {
        self.radii[..self.count].iter().scan(self.y, |bottom, &radius| {
            let y = *bottom-radius;
            *bottom -= radius*1.72;
            Some((self.x, y, radius))
        })
    }

    fn hit(&self, x: f32, y: f32, margin: f32) -> bool {
        self.circles().any(|(cx, cy, r)| (x-cx).powi(2)+(y-cy).powi(2) < (r+margin).powi(2))
    }

    fn top(&self) -> f32 {
        self.circles().last().map_or(self.y, |(_, y, r)| y-r)
    }
}

pub struct Plow { pub bank: usize, pub x: f32 }

pub struct Random(u64);

impl Random {
    pub fn new(seed: u64) -> Self { Self(seed.max(1)) }

    fn value(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 40) as f32)/16_777_216.0
    }

    pub fn range(&mut self, from: f32, to: f32) -> f32 { from+(to-from)*self.value() }
}

pub struct Scene {
    pub width: i32,
    pub height: i32,
    pub obstacles: Vec<Obstacle>,
    pub banks: Vec<Bank>,
    pub flakes: Vec<Flake>,
    pub chunks: Vec<Chunk>,
    pub stacks: Vec<Stack>,
    pub plow: Option<Plow>,
    pub clock: f32,
    pub gust: f32,
    effects: Effects,
    gust_timer: f32,
    gust_direction: f32,
    gust_cleared_edge: bool,
    pub(crate) rng: Random,
    budget: usize,
    accumulated: f32,
    grabbed_mass: f32,
    hand_velocity: (f32,f32),
    relaxed: f32,
    previous_banks: Vec<Bank>,
}

impl Scene {
    pub fn new(width: i32, height: i32, seed: u64) -> Self {
        let budget = ((width as f32*height as f32).sqrt()*0.177) as usize;
        let budget = budget.clamp(86, 420);
        Self {
            width, height, obstacles: Vec::new(), banks: Vec::new(),
            flakes: Vec::with_capacity(budget), chunks: Vec::with_capacity(MAX_DEBRIS),
            stacks: Vec::with_capacity(MAX_STACKS), plow: None, clock: 0.0,
            gust:0.0, effects:Effects::default(),
            gust_timer:80.0+(seed%24) as f32, gust_direction:1.0, gust_cleared_edge:false,
            rng: Random::new(seed), budget, accumulated: 0.0, grabbed_mass: 0.0,
            hand_velocity:(0.0,0.0), relaxed: 0.0,
            previous_banks: Vec::new(),
        }
    }

    pub fn set_layout(&mut self, new: &[Obstacle]) -> bool {
        self.update_layout(new, 1.0/30.0)
    }

    pub fn update_layout(&mut self, new: &[Obstacle], elapsed: f32) -> bool {
        if self.obstacles == new && !self.banks.is_empty() { return false; }
        let initial = self.banks.is_empty();
        self.obstacles.clear();
        self.obstacles.extend_from_slice(new);
        let ground = Obstacle::new(1,Rect::new(0,self.height-1,self.width,self.height),Ledge::Ground);
        let mut old = mem::take(&mut self.previous_banks);
        mem::swap(&mut self.banks,&mut old);
        for obstacle in new.iter().copied().chain([ground]) {
            if obstacle.rect.y0<2 || obstacle.rect.y0>=self.height
                || obstacle.rect.x1<=0 || obstacle.rect.x0>=self.width { continue; }
            let left = obstacle.rect.x0.max(0);
            let right = obstacle.rect.x1.min(self.width);
            let previous = old.iter().position(|b| b.id==obstacle.id).map(|i|old.swap_remove(i));
            let stationary = previous.as_ref().is_some_and(|b|
                b.left==left && b.right==right && b.shape==obstacle
            );
            let mut lift_from = None;
            let mut bank = if stationary { previous.unwrap() } else {
                let mut bank = Bank::new(obstacle,self.width);
                if let Some(mut previous) = previous {
                    let dx = bank.shape.rect.x0-previous.shape.rect.x0;
                    let dy = bank.y-previous.y;
                    if bank.kind==Ledge::Window && (dx.abs()+dy.abs()>=3) {
                        self.shed(&mut previous,dx,dy,elapsed,Some(bank.y));
                    }
                    if !previous.tracks.is_empty() { bank.tracks.resize(bank.levels.len(),0); }
                    for i in 0..bank.levels.len() {
                        let source = bank.x(i)-dx as f32;
                        if source>=previous.left as f32 && source<previous.right as f32 {
                            let index = previous.index(source);
                            bank.levels[i] = previous.levels[index];
                            if !bank.tracks.is_empty() { bank.tracks[i] = previous.tracks[index]; }
                        }
                    }
                    bank.idle = previous.idle;
                    bank.activity = previous.activity;
                    for stack in self.stacks.iter_mut().filter(|s| s.support==bank.id && !s.held) {
                        if dy>1 {
                            stack.support = 0;
                        } else {
                            stack.x += dx as f32;
                            stack.y += dy as f32;
                        }
                    }
                    if dy<0 { lift_from = Some(previous.y); }
                }
                bank
            };
            self.expose(&mut bank,new);
            if let Some(y) = lift_from { self.lift_snow(&mut bank,y); }
            if initial && !stationary {
                let strength = if bank.kind==Ledge::Window {3.2} else {8.0};
                for i in 0..bank.levels.len() {
                    let x = bank.x(i);
                    if bank.exposed(i) {
                        let wave = (x*0.019).sin()*0.26+(x*0.043+2.7).sin()*0.20+0.52;
                        bank.levels[i] = (wave*strength+self.rng.range(-0.4,0.6)).max(0.0);
                    }
                }
            }
            self.banks.push(bank);
        }
        for mut bank in old.drain(..) {
            if bank.kind==Ledge::Window {
                self.shed(&mut bank,0,0,elapsed,None);
            }
        }
        self.previous_banks = old;
        self.banks.sort_unstable_by_key(|bank| bank.y);
        if self.plow.as_ref().is_some_and(|p| !self.banks.iter().any(|b| b.id==p.bank)) {
            self.plow = None;
        }
        true
    }

    fn expose(&self,bank: &mut Bank,windows: &[Obstacle]) {
        let count = bank.exposed.len();
        bank.exposed.fill(true);
        let first = bank.left+CELL/2;
        for obstacle in windows.iter().filter(|o|o.id!=bank.id) {
            if let Some((left,right)) = obstacle.span(bank.y-1)
                && left<bank.right && right>bank.left
            {
                let begin = (((left-first).max(0)+CELL-1)/CELL) as usize;
                let end = (((right-first).max(0)+CELL-1)/CELL) as usize;
                bank.exposed[begin.min(count)..end.min(count)].fill(false);
            }
        }
        let exposed_at = |bank: &Bank,i: usize| {
            let x = bank.x(i).min((bank.right-1) as f32) as i32;
            let top = bank.top(x as f32+0.5);
            !windows.iter().any(|other|
                other.id!=bank.id && other.contains(x,top.floor() as i32-1)
            )
        };
        if bank.shape.radius>0 {
            let left = bank.index((bank.shape.rect.x0+bank.shape.radius) as f32);
            let right = bank.index((bank.shape.rect.x1-bank.shape.radius) as f32);
            for i in (0..=left).chain(right..count) {
                bank.exposed[i] = exposed_at(bank,i);
            }
        }
        bank.exposed[count-1] = exposed_at(bank,count-1);
        bank.exposed_bounds = bank.exposed.iter().position(|&e|e).map_or((0,0),|start|
            (start,bank.exposed.iter().rposition(|&e|e).unwrap()+1));
    }

    fn shed(&mut self,bank: &mut Bank,dx: i32,dy: i32,elapsed: f32,new_y: Option<i32>) {
        let speed = (dx.abs()+dy.abs()) as f32/elapsed.clamp(0.025,0.24);
        let portion = if new_y.is_some() {
            (0.07+speed/3200.0).clamp(0.08,0.36)
        } else { 0.90 };
        let groups = bank.levels.len().div_ceil(9).max(2);
        for start in (0..bank.levels.len()).step_by(groups) {
            if self.chunks.len()>=MAX_DEBRIS { break; }
            let end = (start+groups).min(bank.levels.len());
            let mut mass = 0.0;
            let mut center = 0.0;
            for i in start..end {
                if bank.exposed(i) && bank.levels[i]>0.75 {
                    let moved = bank.levels[i]*portion;
                    center += bank.x(i)*moved;
                    mass += moved;
                }
            }
            if mass<1.6 { continue; }
            for i in start..end {
                if bank.exposed(i) && bank.levels[i]>0.75 { bank.levels[i] *= 1.0-portion; }
            }
            let radius = (mass.sqrt()*0.63).clamp(1.3,5.6);
            let x = (center/mass + if dy<0 {dx as f32*0.45} else {0.0}).clamp(0.0,self.width as f32-1.0);
            let original_top = bank.top(x);
            let y = if dy<0 {original_top+(new_y.unwrap_or(bank.y)-bank.y) as f32} else {original_top};
            self.chunks.push(Chunk {
                x, y:y-radius-1.4, radius,
                vx:(dx as f32/elapsed.max(0.025)*0.36).clamp(-160.0,160.0)+self.rng.range(-38.0,38.0),
                vy:if dy<0 {self.rng.range(-110.0,-29.0)} else {self.rng.range(-28.0,27.0)},
                life:4.0, mass:(mass/radius*0.27).min(3.2),
            });
        }
    }

    fn lift_snow(&mut self,bank: &mut Bank,previous_y: i32) {
        let travel = (previous_y-bank.y) as f32;
        self.flakes.retain(|f| {
            let upper = bank.top(f.x);
            if f.y>=upper && f.y<upper+travel && bank.supports(f.x) {
                bank.deposit(f.x,f.size*0.46);
                false
            } else { true }
        });
        for chunk in &mut self.chunks {
            let upper = bank.top(chunk.x);
            if chunk.y+chunk.radius>=upper && chunk.y<upper+travel && bank.supports(chunk.x) {
                chunk.y = upper-bank.depth(chunk.x)*0.63-chunk.radius;
                chunk.vy = chunk.vy.min(-33.0);
            }
        }
        for stack in self.stacks.iter_mut().filter(|s|!s.held) {
            let upper = bank.top(stack.x);
            if stack.y>=upper && stack.y<upper+travel && bank.supports(stack.x) {
                stack.y = upper-bank.depth(stack.x)*0.63;
                stack.vy = 0.0;
                stack.support = bank.id;
            }
        }
    }

    pub fn transfer_bank_to(&mut self, other: &mut Self, id: usize, dx: i32, dy: i32) {
        if other.banks.iter().any(|b|b.id==id) { return; }
        if let Some(source) = self.banks.iter_mut().find(|b|b.id==id) {
            let mut moved = source.clone();
            for (here,there) in source.levels.iter_mut().zip(&mut moved.levels) {
                *here *= 0.30;
                *there *= 0.70;
            }
            moved.left += dx;
            moved.right += dx;
            moved.shape = moved.shape.offset(dx,dy);
            moved.y += dy;
            other.banks.push(moved);
        }
    }

    pub fn transfer_grab_to(&mut self, other: &mut Self, dx: i32, dy: i32) -> bool {
        if other.stacks.len()>=MAX_STACKS { return false; }
        if let Some(i) = self.stacks.iter().position(|s|s.held) {
            let mut stack = self.stacks.remove(i);
            stack.x += dx as f32;
            stack.y += dy as f32;
            other.stacks.push(stack);
        }
        other.grabbed_mass += mem::take(&mut self.grabbed_mass);
        other.hand_velocity = mem::take(&mut self.hand_velocity);
        true
    }

    pub fn clear(&mut self) {
        self.chunks.clear();
        self.stacks.clear();
        self.plow = None;
        self.grabbed_mass = 0.0;
        self.hand_velocity = (0.0,0.0);
        for bank in &mut self.banks {
            bank.levels.fill(0.0);
            bank.tracks.clear();
            bank.idle = 0.0;
            bank.activity = 0.0;
        }
    }

    pub fn set_effects(&mut self, effects: Effects) {
        if self.effects.tracks && !effects.tracks {
            for bank in &mut self.banks { bank.tracks.clear(); }
        }
        if self.effects.gusts && !effects.gusts {
            self.gust = 0.0;
            if self.gust_timer<=0.0 { self.gust_timer = 62.0; }
        }
        self.effects = effects;
    }

    pub fn at_desktop(&self, x: f32, y: f32) -> bool {
        x >= 0.0 && x < self.width as f32 && y >= 0.0 && y < self.height as f32
            && !self.obstacles.iter().any(|o| o.contains(x as i32, y as i32))
    }

    #[cfg(test)]
    fn can_grab(&self, x: f32, y: f32) -> bool {
        self.at_desktop(x,y) && (
            self.stacks.iter().any(|s| s.count < 3 && s.hit(x,y,5.0))
            || self.banks.iter().any(|b| {
                let depth = b.depth(x);
                depth>0.8 && y<=b.top(x) && y>=b.top(x)-depth-15.0
            })
        )
    }

    fn new_flake(&mut self, spread: bool) -> Flake {
        let depth = self.rng.range(0.0,1.0);
        Flake {
            x: self.rng.range(0.0,self.width as f32),
            y: if spread { self.rng.range(0.0,self.height as f32) } else { -5.0 },
            size: 0.62+depth*depth*2.35,
            alpha: (60.0+depth*166.0) as u8,
            phase: self.rng.range(0.0,6.28),
            drift: self.rng.range(-13.0,11.0),
            speed: 26.0+depth*depth*82.0,
        }
    }

    pub fn seed_flakes(&mut self) {
        for _ in self.flakes.len()..self.budget {
            let flake = self.new_flake(true);
            self.flakes.push(flake);
        }
    }

    pub fn gesture(&mut self, p: Pointer, dt: f32) {
        if p.press { self.hand_velocity = (0.0,0.0); }
        let moving = (p.dx*p.dx+p.dy*p.dy).sqrt();
        if self.effects.throws && (p.down || (p.release && moving>1.0)) {
            let weight = dt/(0.032+dt);
            self.hand_velocity.0 += ((p.dx/dt).clamp(-2200.0,2200.0)-self.hand_velocity.0)*weight;
            self.hand_velocity.1 += ((p.dy/dt).clamp(-2200.0,2200.0)-self.hand_velocity.1)*weight;
        }
        if p.press && p.visible
            && let Some(s) = self.stacks.iter_mut().rev().find(|s| s.count < 3 && s.hit(p.x,p.y,5.0))
        {
            s.held = true;
            s.thrown = false;
            s.support = 0;
            s.vx = 0.0;
            s.vy = 0.0;
        }
        if (p.down || (p.release && (p.dx!=0.0 || p.dy!=0.0)))
            && let Some(s) = self.stacks.iter_mut().find(|s| s.held)
        {
            s.x = p.x;
            s.y = p.y+s.radii[0]*0.55;
            constrain_stack(s,self.width,self.height);
        }
        if p.down && p.visible && moving>0.65 {
                // Sample along the gesture, so a quick sweep crosses narrow ledges too.
                let samples = ((moving/7.0) as usize).clamp(1,10);
                let amount = (moving/samples as f32*0.29).min(3.75);
                for i in 0..samples {
                    let f = i as f32/samples as f32;
                    let x = p.x-p.dx*f;
                    let y = p.y-p.dy*f;
                    for b in &mut self.banks {
                        let depth = b.depth(x);
                        let top = b.top(x);
                        if depth>0.0 && y<top+2.0 && y>=top-depth-15.0 {
                            self.grabbed_mass += b.remove(x,8.0,amount);
                        }
                    }
                }
                if self.grabbed_mass > 3.0
                    && !self.stacks.iter().any(|s| s.held)
                    && self.stacks.len() < MAX_STACKS
                {
                    self.stacks.push(Stack::ball(p.x,p.y+5.0,4.0,true));
                }
                if self.grabbed_mass > 0.0
                    && let Some(s) = self.stacks.iter_mut().find(|s| s.held && s.count == 1)
                {
                    s.radii[0] = (s.radii[0].powi(2)+self.grabbed_mass*1.74).sqrt().min(28.0);
                    self.grabbed_mass = 0.0;
                }
        }
        if p.release || (!p.down && self.stacks.iter().any(|s| s.held)) {
            self.grabbed_mass = 0.0;
            let (vx,vy) = mem::take(&mut self.hand_velocity);
            if let Some(i) = self.stacks.iter().position(|s| s.held) {
                if self.effects.throws && p.release && p.visible && self.stacks[i].count==1
                    && (vx*vx+vy*vy)>=570.0*570.0
                {
                    let ball = &mut self.stacks[i];
                    ball.held = false;
                    ball.thrown = true;
                    ball.support = 0;
                    ball.vx = (vx*0.74).clamp(-1020.0,1020.0);
                    ball.vy = (vy*0.58-125.0).clamp(-720.0,380.0);
                    return;
                }
                let grabbed = &self.stacks[i];
                let base = self.stacks.iter().enumerate().filter(|(j,s)|
                    *j != i && !s.held && s.count+grabbed.count <= 3
                    && (s.x-grabbed.x).abs() < 15.0+s.radii[0]*0.36
                    && (s.top()-grabbed.y).abs() < 17.0
                ).min_by(|(_,a),(_,b)| ((a.x-grabbed.x).abs()+(a.top()-grabbed.y).abs())
                    .total_cmp(&((b.x-grabbed.x).abs()+(b.top()-grabbed.y).abs()))).map(|(i,_)|i);
                if let Some(j) = base {
                    let other = self.stacks.remove(i);
                    let base = &mut self.stacks[j-usize::from(j>i)];
                    base.radii[base.count..base.count+other.count].copy_from_slice(&other.radii[..other.count]);
                    base.count += other.count;
                    base.radii[..base.count].sort_unstable_by(|a,b| b.total_cmp(a));
                } else {
                    let s = &mut self.stacks[i];
                    s.held = false;
                    s.vx = (p.dx/dt*0.10).clamp(-170.0,170.0);
                    s.vy = (p.dy/dt*0.12).clamp(-145.0,125.0);
                }
            }
        }
        if p.visible && !p.down && !p.release && moving/dt>1050.0 {
            let mut i = 0;
            while i < self.stacks.len() {
                let s = &self.stacks[i];
                let hit = s.count == 3 && s.circles().any(|(x,y,r)|
                    segment_distance_squared(x,y,p.x-p.dx,p.y-p.dy,p.x,p.y) < (r+4.0).powi(2)
                );
                if hit {
                    let stack = self.stacks.swap_remove(i);
                    self.burst(&stack,(p.dx/dt*0.08).clamp(-130.0,130.0));
                } else { i += 1; }
            }
        }
    }

    fn burst(&mut self,stack: &Stack,kick: f32) {
        for (x,y,r) in stack.circles() {
            for _ in 0..10 {
                if self.chunks.len()>=MAX_DEBRIS { return; }
                self.chunks.push(Chunk {
                    x:x+self.rng.range(-r*0.65,r*0.65),y:y+self.rng.range(-r*0.6,r*0.6),
                    radius:self.rng.range(1.6,(r*0.40).max(2.2)),
                    vx:self.rng.range(-125.0,125.0)+kick,
                    vy:self.rng.range(-134.0,-29.0),life:4.0,mass:0.93,
                });
            }
        }
    }

    fn move_projectiles(&mut self,dt: f32) {
        let mut i = 0;
        while i<self.stacks.len() {
            if !self.stacks[i].thrown { i+=1; continue; }
            let ball = &mut self.stacks[i];
            let radius = ball.radii[0];
            let old = (ball.x,ball.y-radius);
            ball.vy = (ball.vy+420.0*dt).min(770.0);
            let next = (old.0+ball.vx*dt,old.1+ball.vy*dt);
            let kinetic = ball.vx;
            let mut first = self.obstacles.iter().filter(|o|o.kind==Ledge::Window)
                .filter_map(|window|window_impact(*window,old,next,radius))
                .min_by(f32::total_cmp).map(|time|(time,None));
            for (j,stack) in self.stacks.iter().enumerate().filter(|(_,s)|s.count==3) {
                for (x,y,r) in stack.circles() {
                    if let Some(time) = circle_impact(old,next,(x,y),radius+r)
                        && first.is_none_or(|(earlier,_)|time<earlier)
                    {
                        first = Some((time,Some(j)));
                    }
                }
            }
            let landing = self.banks.iter().filter(|bank|bank.kind!=Ledge::Window)
                .find_map(|bank| {
                    if !bank.supports(next.0) { return None; }
                    let y = bank.top(next.0)-bank.depth(next.0)*0.63-radius;
                    (old.1<=y && next.1>=y && next.1>old.1)
                        .then(|| ((y-old.1)/(next.1-old.1),bank.id,y+radius))
                });
            if let Some((time,target)) = first
                && landing.is_none_or(|(floor,_,_)|time<=floor)
            {
                let mut projectile = self.stacks.swap_remove(i);
                projectile.x = old.0+(next.0-old.0)*time;
                projectile.y = old.1+(next.1-old.1)*time+radius;
                if let Some(index) = target {
                    let remaining = self.stacks.len();
                    let moved_index = if index==remaining {i} else {index};
                    let snowman = self.stacks.remove(moved_index);
                    self.burst(&snowman,(kinetic*0.25).clamp(-185.0,185.0));
                    if moved_index<i { i-=1; }
                }
                let kick = if target.is_some() {kinetic*0.18} else {-kinetic*0.17};
                self.burst(&projectile,kick.clamp(-165.0,165.0));
                continue;
            }
            let ball = &mut self.stacks[i];
            ball.x = next.0;
            ball.y = next.1+radius;
            if let Some((_,support,bottom)) = landing {
                ball.y = bottom;
                ball.support = support;
                ball.vy = 0.0;
                ball.vx *= 0.37;
                ball.thrown = false;
            } else if ball.y>=self.height as f32-1.0 {
                ball.thrown = false;
            }
            constrain_stack(ball,self.width,self.height);
            i+=1;
        }
    }

    pub fn garlands(&self) -> impl Iterator<Item = ((f32,f32),(f32,f32))> + '_ {
        self.stacks.iter().filter(|s|self.effects.garlands && s.count==3 && !s.held)
            .filter_map(|left| {
                let (_,y,r) = left.circles().nth(1)?;
                let right = self.stacks.iter().filter(|s| {
                    let distance = s.x-left.x;
                    s.count==3 && !s.held && (46.0..=235.0).contains(&distance)
                        && (s.y-left.y).abs()<=45.0
                }).min_by(|a,b|a.x.total_cmp(&b.x))?;
                let (_,other_y,other_r) = right.circles().nth(1)?;
                Some(((left.x+r*0.88,y-r*0.22),(right.x-other_r*0.88,other_y-other_r*0.22)))
            })
    }

    fn trace_pointer(&mut self,p: Pointer) {
        if !p.visible || p.dx.abs()+p.dy.abs()<0.65 { return; }
        let Some(bank) = self.banks.iter_mut().find(|b| {
            let depth = b.depth(p.x);
            depth>1.25 && p.y<=b.top(p.x)+0.4 && p.y>=b.top(p.x)-depth-2.0
        }) else { return; };
        if !p.down {
            let distance = p.dx.abs().max(p.dy.abs());
            let samples = ((distance/CELL as f32).ceil() as usize).clamp(1,8);
            for i in 0..samples {
                let t = i as f32/samples as f32;
                let x = p.x-p.dx*t;
                let y = p.y-p.dy*t;
                let top = bank.top(x);
                if y>=top-bank.depth(x)-2.0 && y<=top+0.4 {
                    bank.mark_track(x,4.2,110);
                }
            }
        } else if let Some(stack) = self.stacks.iter().find(|s|s.held) {
            let radius = stack.radii[0];
            bank.mark_track(p.x,radius*0.48+4.0,198);
        }
    }

    fn advance_gust(&mut self, dt: f32) {
        if !self.effects.gusts { return; }
        let previous = self.gust_timer;
        self.gust_timer -= dt;
        if self.gust_timer>0.0 { return; }
        if previous>0.0 {
            self.gust_cleared_edge = false;
            self.gust_direction = if self.rng.value()>0.5 {1.0} else {-1.0};
        }
        let phase = -self.gust_timer/4.2;
        if phase>=1.0 {
            self.gust = 0.0;
            self.gust_timer = self.rng.range(84.0,151.0);
            return;
        }
        let bell = 4.0*phase*(1.0-phase);
        self.gust = self.gust_direction*95.0*bell*bell;
        if phase>0.29 && !self.gust_cleared_edge {
            self.gust_cleared_edge = true;
            self.scatter_edge();
        }
    }

    fn scatter_edge(&mut self) {
        let right = self.gust_direction>0.0;
        let Some((bank_index,edge)) = self.banks.iter().enumerate()
            .filter(|(_,b)|b.kind==Ledge::Window && b.levels.len()>=8)
            .find_map(|(i,b)| {
                let edge = if right { b.levels.len().saturating_sub(6)..b.levels.len() } else {0..6};
                edge.clone().any(|j|b.exposed(j) && b.levels[j]>2.0).then_some((i,edge))
            }) else { return; };
        let bank = &mut self.banks[bank_index];
        for i in edge {
            if self.chunks.len()>=MAX_DEBRIS { break; }
            if !bank.exposed(i) || bank.levels[i]<1.4 { continue; }
            let amount = (bank.levels[i]*0.27).min(2.4);
            bank.levels[i] -= amount;
            let x = bank.x(i);
            self.chunks.push(Chunk {
                x, y:bank.top(x)-bank.levels[i]-1.4,
                radius:self.rng.range(1.0,2.65),
                vx:self.gust_direction*self.rng.range(49.0,89.0),
                vy:self.rng.range(-47.0,-17.0), life:3.0, mass:amount*0.39,
            });
        }
    }

    pub fn studio_start_gust(&mut self) { self.gust_timer = 0.01; }

    pub fn step(&mut self, dt: f32, p: Pointer) {
        let dt = dt.clamp(0.001,0.1);
        self.clock = (self.clock+dt) % 3600.0;
        self.gesture(p,dt);
        if self.effects.tracks { self.trace_pointer(p); }
        self.advance_gust(dt);
        let wind = (self.clock*0.38).sin()*16.0+(self.clock*0.91).sin()*5.0+self.gust;
        let pointer_dx = (p.dx/dt/30.0).clamp(-48.0,48.0);
        let pointer_dy = (p.dy/dt/30.0).clamp(-48.0,48.0);

        let mut i = 0;
        while i < self.flakes.len() {
            let flake = &mut self.flakes[i];
            let dx = flake.x-p.x;
            let dy = flake.y-p.y;
            let mut lift = 0.0;
            if p.visible {
                let distance = dx*dx+dy*dy;
                if distance < 45.0*45.0 {
                    let amount = 1.0-distance/(45.0*45.0);
                    flake.drift += (dx*3.1+pointer_dx*4.5)*amount*dt;
                    lift = (-24.0+dy*0.8+pointer_dy*1.7)*amount;
                }
            }
            flake.phase += dt*(1.0+flake.size*0.5);
            flake.drift *= 1.0-dt*0.85;
            let previous = flake.y;
            flake.x += (wind+flake.drift+flake.phase.sin()*(7.0+flake.size*3.3))*dt;
            flake.y += (flake.speed+lift).max(3.0)*dt;
            if flake.x < -5.0 { flake.x += self.width as f32+10.0; }
            if flake.x > self.width as f32+5.0 { flake.x -= self.width as f32+10.0; }
            if let Some((j,_)) = floor(&self.banks,flake.x,previous,flake.y) {
                self.banks[j].deposit(flake.x,0.34+flake.size*0.43);
                self.flakes.swap_remove(i);
            } else if flake.y > self.height as f32+5.0 {
                self.flakes.swap_remove(i);
            } else { i += 1; }
        }
        self.accumulated = (self.accumulated+dt*(self.budget as f32/13.0)).min(8.0);
        while self.accumulated >= 1.0 && self.flakes.len() < self.budget {
            self.accumulated -= 1.0;
            let flake = self.new_flake(false);
            self.flakes.push(flake);
        }

        for s in &mut self.stacks {
            if s.thrown { continue; }
            if s.held {
                constrain_stack(s,self.width,self.height);
                continue;
            }
            let old = s.y;
            let previous_x = s.x;
            s.x += s.vx*dt;
            constrain_stack(s,self.width,self.height);
            if self.effects.tracks && (s.x-previous_x).abs()>0.55
                && let Some(bank) = self.banks.iter_mut().find(|b|b.id==s.support)
            {
                bank.mark_track(s.x,s.radii[0]*0.47+3.0,188);
            }
            if let Some(bank) = self.banks.iter().find(|b| b.id==s.support && b.supports(s.x)) {
                let top = ball_top(bank,s.x,s.radii[0]);
                s.y = top-bank.depth(s.x)*0.63+0.5;
                s.vx *= (1.0-8.0*dt).max(0.0);
            } else {
                s.support = 0;
                s.vy = (s.vy+400.0*dt).min(770.0);
                s.y += s.vy*dt;
                s.vx *= 1.0-0.42*dt;
                if let Some((j,y)) = ball_floor(&self.banks,s.x,old-1.0,s.y,s.radii[0]) {
                    s.y = y;
                    s.vy = 0.0;
                    s.vx *= 0.44;
                    s.support = self.banks[j].id;
                }
            }
            // A ledge can move below a ball between frames. Catch the ball even if it missed that collision.
            if s.y>self.height as f32-1.0 {
                if let Some(bank) = self.banks.iter().rev().find(|b|b.supports(s.x)) {
                    s.y = ball_top(bank,s.x,s.radii[0])-bank.depth(s.x)*0.63;
                    s.support = bank.id;
                }
                s.vy = 0.0;
            }
            constrain_stack(s,self.width,self.height);
        }
        if self.stacks.iter().any(|s|s.thrown) { self.move_projectiles(dt); }

        let mut i = 0;
        while i < self.chunks.len() {
            let part = &mut self.chunks[i];
            let previous = part.y+part.radius*0.68;
            part.vy += 340.0*dt;
            part.vx *= 1.0-dt*0.65;
            part.x += part.vx*dt;
            part.y += part.vy*dt;
            part.life -= dt;
            if let Some((j,_)) = floor(&self.banks,part.x,previous,part.y+part.radius*0.68) {
                if part.mass > 0.0 { self.banks[j].deposit(part.x,part.radius*part.mass); }
                self.chunks.swap_remove(i);
            } else if part.life <= 0.0 || part.y > self.height as f32+28.0 {
                self.chunks.swap_remove(i);
            } else { i += 1; }
        }
        self.banks_and_plow(dt,p);
    }

    fn banks_and_plow(&mut self, dt: f32, p: Pointer) {
        self.relaxed += dt;
        for bank in &mut self.banks {
            bank.activity = (bank.activity-dt).max(0.0);
            if p.visible && p.x >= bank.left as f32 && p.x < bank.right as f32
                && (p.y-bank.y as f32).abs()<31.0 && (p.dx.abs()+p.dy.abs()>0.5 || p.down)
            {
                bank.activity = 3.0;
                bank.idle = 0.0;
            } else if bank.activity <= 0.0 {
                bank.idle += dt;
            }
            if self.relaxed > 0.33 {
                if !bank.tracks.is_empty() { bank.age_tracks(); }
                for i in 1..bank.levels.len() {
                    if !bank.exposed(i-1) || !bank.exposed(i) { continue; }
                    let d = bank.levels[i-1]-bank.levels[i];
                    if d.abs() > 0.95 {
                        let amount = d*0.16;
                        bank.levels[i-1] -= amount;
                        bank.levels[i] += amount;
                    }
                }
            }
        }
        if self.relaxed > 0.33 { self.relaxed = 0.0; }
        if let Some(plow) = &mut self.plow {
            if let Some(bank) = self.banks.iter_mut().find(|b| b.id==plow.bank) {
                let previous = plow.x;
                plow.x += 105.0*dt;
                let left = bank.index(previous+13.0);
                let right = bank.index(plow.x+24.0);
                let mut removed = 0.0;
                for j in left..=right {
                    if bank.exposed(j) {
                        let amount = bank.levels[j].min(240.0*dt);
                        bank.levels[j] -= amount;
                        if let Some(track) = bank.tracks.get_mut(j) {
                            *track = track.saturating_sub((amount*48.0) as u8);
                        }
                        removed += amount;
                    }
                }
                if removed > 0.8 && self.chunks.len() < MAX_DEBRIS && self.rng.value() < 0.62 {
                    self.chunks.push(Chunk {
                        x: plow.x+25.0, y: bank.y as f32-5.0, radius: self.rng.range(0.85,2.1),
                        vx: self.rng.range(38.0,105.0), vy: self.rng.range(-62.0,-22.0), life: 1.6, mass: 0.0,
                    });
                }
                if plow.x > bank.right as f32+24.0 {
                    bank.idle = -25.0;
                    self.plow = None;
                }
            } else {
                self.plow = None;
            }
        } else if let Some(bank) = self.banks.iter_mut().find(|b|
            b.kind == Ledge::Window && b.idle > SWEEP_DELAY && b.right-b.left > 180
            && b.levels.iter().filter(|&&d| d>2.6).count() > 10
        ) {
            self.plow = Some(Plow { bank: bank.id, x: bank.left as f32-21.0 });
            bank.idle = 0.0;
        }
    }

    pub fn snow_mass(&self) -> f32 {
        self.banks.iter().flat_map(|b|&b.levels).sum()
    }

    pub fn studio_snowman(&mut self, x: f32, bottom: f32, support: usize) {
        if self.stacks.len() < MAX_STACKS {
            let mut s = Stack::ball(x,bottom,25.0,false);
            s.count = 3;
            s.radii = [25.0,18.0,13.2];
            s.support = support;
            self.stacks.push(s);
        }
    }

    pub fn plow_now(&mut self) {
        if self.plow.is_none()
            && let Some(bank) = self.banks.iter_mut().filter(|b| b.kind==Ledge::Window)
                .max_by(|a,b| a.levels.iter().sum::<f32>().total_cmp(&b.levels.iter().sum::<f32>()))
        {
            bank.idle = SWEEP_DELAY+1.0;
        }
    }
}

fn constrain_stack(stack: &mut Stack, width: i32, height: i32) {
    let radius = stack.radii[0];
    let x = stack.x.clamp(radius,(width as f32-radius).max(radius));
    if stack.x!=x {
        stack.x = x;
        stack.vx *= -0.16;
    }
    let top = stack.y-stack.top();
    let bottom = (height as f32-1.0).max(0.0);
    if stack.y<top {
        stack.y = top.min(bottom);
        stack.vy = stack.vy.max(0.0);
    }
    if stack.y>bottom {
        stack.y = bottom;
        stack.vy = 0.0;
    }
}

fn circle_impact(from: (f32,f32),to: (f32,f32),center: (f32,f32),r: f32) -> Option<f32> {
    let (x,y) = (from.0-center.0,from.1-center.1);
    let (dx,dy) = (to.0-from.0,to.1-from.1);
    let a = dx*dx+dy*dy;
    let b = x*dx+y*dy;
    let c = x*x+y*y-r*r;
    if c<=0.0 { return (b<0.0).then_some(0.0); }
    let discriminant = b*b-a*c;
    if a<0.0001 || discriminant<0.0 { return None; }
    let time = (-b-discriminant.sqrt())/a;
    (0.0..=1.0).contains(&time).then_some(time)
}

fn rectangle_impact(from: (f32,f32),to: (f32,f32),bounds: (f32,f32,f32,f32)) -> Option<f32> {
    let mut enter = -f32::INFINITY;
    let mut exit = f32::INFINITY;
    for (a,b,low,high) in [(from.0,to.0,bounds.0,bounds.2),(from.1,to.1,bounds.1,bounds.3)] {
        let delta = b-a;
        if delta.abs()<0.0001 {
            if a<low || a>high { return None; }
            continue;
        }
        let first = (low-a)/delta;
        let last = (high-a)/delta;
        enter = enter.max(first.min(last));
        exit = exit.min(first.max(last));
    }
    (enter>=0.0 && enter<=exit && enter<=1.0).then_some(enter)
}

fn window_impact(window: Obstacle,from: (f32,f32),to: (f32,f32),r: f32) -> Option<f32> {
    let rect = window.rect;
    let (l,t,h,b) = (rect.x0 as f32,rect.y0 as f32,rect.x1 as f32,rect.y1 as f32);
    if from.0.min(to.0)>h+r || from.0.max(to.0)<l-r
        || from.1.min(to.1)>b+r || from.1.max(to.1)<t-r { return None; }
    let corner = window.radius as f32;
    let clearance = |point: (f32,f32)| {
        let x = (point.0-(l+h)*0.5).abs()-((h-l)*0.5-corner);
        let y = (point.1-(t+b)*0.5).abs()-((b-t)*0.5-corner);
        (x.max(0.0).powi(2)+y.max(0.0).powi(2)).sqrt()+x.max(y).min(0.0)-corner-r
    };
    let initial = clearance(from);
    if initial<=0.0 && clearance(to)<initial { return Some(0.0); }
    let (left,right,top,bottom) = (l+corner,h-corner,t+corner,b-corner);
    let straight = [
        rectangle_impact(from,to,(left,t-r,right,b+r)),
        rectangle_impact(from,to,(l-r,top,h+r,bottom)),
    ];
    let rounded = [(left,top),(right,top),(left,bottom),(right,bottom)].into_iter()
        .map(|center|circle_impact(from,to,center,corner+r));
    straight.into_iter().chain(rounded).flatten().min_by(f32::total_cmp)
}

fn floor(banks: &[Bank], x: f32, start: f32, end: f32) -> Option<(usize,f32)> {
    if end < start { return None; }
    for (i,b) in banks.iter().enumerate() {
        if !b.supports(x) { continue; }
        let top = b.top(x);
        let y = top-b.depth(x)*0.63;
        if end>=y && start<=top+0.1 { return Some((i,y)); }
    }
    None
}

fn ball_top(bank: &Bank,x: f32,radius: f32) -> f32 {
    let mut surface = bank.top(x);
    // Measure the underside of a ball at both shoulders as well as the center.
    // Its rim can touch the flat ledge while the center is over the rounding.
    if surface>bank.y as f32 {
        for dx in [-0.5*radius,0.5*radius] {
            if bank.supports(x+dx) {
                surface = surface.min(bank.top(x+dx)+radius*0.134);
            }
        }
    }
    surface
}

fn ball_floor(banks: &[Bank],x: f32,start: f32,end: f32,radius: f32) -> Option<(usize,f32)> {
    if end<start { return None; }
    banks.iter().enumerate().find_map(|(i,bank)| {
        if !bank.supports(x) { return None; }
        let top = ball_top(bank,x,radius);
        let y = top-bank.depth(x)*0.63;
        (end>=y && start<=top+0.1).then_some((i,y))
    })
}

fn segment_distance_squared(x: f32, y: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let (dx,dy) = (bx-ax,by-ay);
    let ratio = (((x-ax)*dx+(y-ay)*dy)/(dx*dx+dy*dy).max(0.001)).clamp(0.0,1.0);
    (x-ax-dx*ratio).powi(2)+(y-ay-dy*ratio).powi(2)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> Scene {
        let mut scene = Scene::new(500,400,123);
        scene.set_layout(&[
            Obstacle::new(2,Rect::new(75,220,470,349),Ledge::Window),
            Obstacle::new(3,Rect::new(120,186,240,264),Ledge::Window),
            Obstacle::new(4,Rect::new(0,376,500,400),Ledge::Taskbar),
        ]);
        scene
    }

    #[test]
    fn ledges_are_bounded_and_occlusion_blocks_deposits() {
        let mut scene = setup();
        let ledge = scene.banks.iter_mut().find(|b|b.id==2).unwrap();
        for _ in 0..150 { ledge.deposit(390.0,1.0); ledge.deposit(170.0,1.0); }
        assert_eq!(ledge.depth(390.0),16.0);
        assert_eq!(ledge.depth(170.0),0.0);
        assert!(scene.at_desktop(380.0,216.0));
        assert!(!scene.at_desktop(170.0,216.0));
    }

    #[test]
    fn mouse_collects_snow_and_builds_then_breaks_a_snowman() {
        let mut scene = setup();
        let ledge = scene.banks.iter_mut().find(|b|b.id==2).unwrap();
        ledge.levels.fill(9.0);
        let mass = scene.snow_mass();
        assert!(scene.can_grab(380.0,213.0));
        scene.step(1.0/30.0,Pointer{x:388.0,y:212.0,dx:16.0,visible:true,press:true,down:true,..Pointer::default()});
        assert!(scene.snow_mass()<mass);
        assert!(scene.stacks[0].radii[0]>4.0);
        assert!(scene.stacks[0].held);
        scene.stacks.clear();
        scene.grabbed_mass = 0.0;
        let mut base = Stack::ball(385.0,213.0,21.0,false);
        base.support = 2;
        scene.stacks.push(base);
        for radius in [14.0,9.0] {
            let height = scene.stacks[0].top();
            let ball = Stack::ball(387.0,height+2.0,radius,true);
            scene.stacks.push(ball);
            scene.step(1.0/30.0,Pointer{release:true,..Pointer::default()});
        }
        assert_eq!(scene.stacks.len(),1);
        assert_eq!(scene.stacks[0].count,3);
        let y = scene.stacks[0].top()+22.0;
        scene.step(1.0/30.0,Pointer{x:430.0,y,dx:95.0,visible:true,..Pointer::default()});
        assert!(scene.stacks.is_empty());
        assert!(!scene.chunks.is_empty());
        for _ in 0..160 { scene.step(1.0/30.0,Pointer::default()); }
        assert!(scene.chunks.is_empty());
    }

    #[test]
    fn idle_plow_traverses_and_clears_its_window() {
        let mut scene = setup();
        let ledge = scene.banks.iter_mut().find(|b|b.id==2).unwrap();
        ledge.levels.fill(9.0);
        ledge.idle = SWEEP_DELAY-0.01;
        scene.step(1.0/30.0,Pointer::default());
        assert_eq!(scene.plow.as_ref().unwrap().bank,2);
        for _ in 0..155 { scene.step(1.0/30.0,Pointer::default()); }
        assert!(scene.plow.is_none());
        let ledge = scene.banks.iter().find(|b|b.id==2).unwrap();
        assert!(ledge.depth(365.0)<1.9);
    }

    #[test]
    fn descending_window_sheds_snow_and_releases_a_ball() {
        let mut scene = setup();
        let bank = scene.banks.iter_mut().find(|b|b.id==2).unwrap();
        bank.levels.fill(11.0);
        let mut ball = Stack::ball(385.0,213.0,17.0,false);
        ball.support = 2;
        scene.stacks.push(ball);
        let mut windows = scene.obstacles.clone();
        windows[0].rect = windows[0].rect.offset(0,55);
        scene.update_layout(&windows,1.0/30.0);
        assert_eq!(scene.stacks[0].support,0);
        assert_eq!(scene.stacks[0].y,213.0);
        assert!(scene.chunks.iter().any(|chunk|chunk.y<220.0));
        scene.step(1.0/30.0,Pointer::default());
        assert!((213.0..225.0).contains(&scene.stacks[0].y));
        assert!(scene.banks.iter().find(|b|b.id==2).unwrap().depth(385.0)>2.0);
    }

    #[test]
    fn rising_window_catches_snow_and_pushes_a_loose_ball_up() {
        let mut scene = setup();
        scene.flakes.push(Flake {
            x:384.0,y:207.0,size:2.0,alpha:200,phase:0.0,drift:0.0,speed:45.0,
        });
        scene.stacks.push(Stack::ball(395.0,214.0,12.0,false));
        let mut windows = scene.obstacles.clone();
        windows[0].rect = windows[0].rect.offset(0,-50);
        scene.update_layout(&windows,1.0/30.0);
        assert!(scene.flakes.is_empty());
        assert_eq!(scene.stacks[0].support,2);
        assert!(scene.stacks[0].y<=170.0);
    }

    #[test]
    fn hard_bounds_keep_balls_on_screen_after_support_disappears() {
        let mut scene = setup();
        scene.clear();
        let mut ball = Stack::ball(498.0,415.0,17.0,false);
        ball.vy = 600.0;
        ball.vx = 160.0;
        ball.support = 2;
        scene.stacks.push(ball);
        scene.set_layout(&[]);
        for _ in 0..55 { scene.step(1.0/30.0,Pointer::default()); }
        let ball = &scene.stacks[0];
        assert!(ball.y<=399.0 && ball.y>=395.0);
        assert!(ball.x+17.0<=500.0);
        assert_eq!(ball.vy,0.0);
    }

    #[test]
    fn snow_and_a_held_ball_can_move_between_stacked_displays() {
        let mut lower = setup();
        lower.banks.iter_mut().find(|b|b.id==2).unwrap().levels.fill(10.0);
        lower.stacks.push(Stack::ball(390.0,107.0,12.0,true));
        let mut upper = Scene::new(500,400,321);
        upper.set_layout(&[]);
        lower.transfer_bank_to(&mut upper,2,0,400);
        assert!(lower.transfer_grab_to(&mut upper,0,400));
        upper.set_layout(&[Obstacle::new(2,Rect::new(75,330,470,540),Ledge::Window)]);
        upper.step(1.0/30.0,Pointer {
            x:395.0,y:352.0,down:true,visible:true,..Pointer::default()
        });
        assert!(upper.banks.iter().find(|b|b.id==2).unwrap().depth(390.0)>2.0);
        assert!(upper.stacks[0].held);
        assert!(upper.stacks[0].y<=399.0);
        assert!(lower.stacks.is_empty());
    }

    #[test]
    fn particles_meet_the_rounded_edge_below_the_flat_ledge() {
        let mut scene = Scene::new(180,120,23);
        let frame = Rect::new(30,40,130,100);
        scene.set_layout(&[Obstacle::new(23,frame,Ledge::Window).rounded(8)]);
        scene.clear();
        let banks = &scene.banks;
        assert!(floor(banks,31.0,38.0,42.0).is_none());
        assert_eq!(floor(banks,50.0,38.0,42.0).map(|(_,y)|y),Some(40.0));
        let (_,height) = floor(banks,31.0,42.0,48.0).unwrap();
        assert!(height>43.0 && height<46.0);
        assert!(scene.at_desktop(30.0,40.0));
        assert!(!scene.at_desktop(38.0,40.0));
    }

    #[test]
    fn grabbed_ball_follows_across_an_occluded_window_and_drops_on_release() {
        let mut scene = setup();
        scene.stacks.push(Stack::ball(385.0,211.0,11.0,true));
        assert!(!scene.at_desktop(358.0,250.0));
        let before = scene.snow_mass();
        scene.step(1.0/60.0,Pointer {
            x:358.0,y:250.0,dx:-27.0,dy:39.0,down:true,..Pointer::default()
        });
        assert!(scene.stacks[0].held);
        assert_eq!(scene.stacks[0].x,358.0);
        assert!(scene.stacks[0].y>250.0);
        assert_eq!(scene.snow_mass(),before);
        scene.step(1.0/60.0,Pointer {
            x:340.0,y:263.0,dx:-18.0,dy:13.0,release:true,..Pointer::default()
        });
        assert!(!scene.stacks[0].held);
        assert!(scene.stacks[0].x<358.0 && scene.stacks[0].y>263.0);
    }

    #[test]
    fn traces_are_cosmetic_fade_and_switch_off_independently() {
        let mut scene = setup();
        let bank = scene.banks.iter_mut().find(|b|b.id==2).unwrap();
        bank.levels.fill(9.0);
        let mass = scene.snow_mass();
        let pointer = Pointer{x:410.0,y:215.0,dx:19.0,visible:true,..Pointer::default()};
        scene.trace_pointer(pointer);
        assert_eq!(scene.snow_mass(),mass);
        let bank = scene.banks.iter_mut().find(|b|b.id==2).unwrap();
        assert!(bank.tracks.iter().any(|&v|v>0));
        for _ in 0..37 { bank.age_tracks(); }
        assert!(bank.tracks.is_empty());
        scene.trace_pointer(pointer);
        scene.set_effects(Effects{tracks:false,..Effects::default()});
        scene.step(1.0/60.0,pointer);
        assert!(scene.banks.iter().all(|b|b.tracks.is_empty()));
        scene.studio_start_gust();
        for _ in 0..50 { scene.advance_gust(1.0/30.0); }
        assert!(scene.gust.abs()>50.0);
        assert!(!scene.chunks.is_empty());
        scene.set_effects(Effects{gusts:false,..Effects::default()});
        assert_eq!(scene.gust,0.0);
        scene.studio_start_gust();
        for _ in 0..50 { scene.advance_gust(1.0/30.0); }
        assert_eq!(scene.gust,0.0);
    }

    #[test]
    fn exposed_intervals_agree_with_point_collision_on_clipped_rounded_ledges() {
        let mut scene = Scene::new(209,168,12);
        let windows = [
            Obstacle::new(2,Rect::new(-12,39,103,112),Ledge::Window).rounded(15),
            Obstacle::new(3,Rect::new(36,83,225,147),Ledge::Window).rounded(8),
            Obstacle::new(4,Rect::new(98,35,142,113),Ledge::Window).rounded(13),
            Obstacle::new(5,Rect::new(156,43,208,99),Ledge::Window).rounded(9),
        ];
        scene.set_layout(&windows);
        for bank in &scene.banks {
            for i in 0..bank.levels.len() {
                let x = bank.x(i).min((bank.right-1) as f32) as i32;
                let y = bank.top(x as f32+0.5).floor() as i32-1;
                let expected = !windows.iter().any(|o|o.id!=bank.id && o.contains(x,y));
                assert_eq!(bank.exposed(i),expected,"bank {} cell {i}",bank.id);
            }
        }
    }

    #[test]
    fn quick_visible_release_throws_and_slow_release_places_the_ball() {
        let mut scene = Scene::new(700,400,43);
        scene.set_layout(&[]);
        scene.stacks.push(Stack::ball(84.0,170.0,12.0,true));
        scene.gesture(Pointer{x:110.0,y:162.0,dx:26.0,visible:true,down:true,..Pointer::default()},1.0/60.0);
        scene.gesture(Pointer{x:134.0,y:162.0,dx:24.0,visible:true,release:true,..Pointer::default()},1.0/60.0);
        assert!(scene.stacks[0].thrown);
        assert!(scene.stacks[0].vx>500.0 && scene.stacks[0].vy<0.0);
        scene.stacks.clear();
        scene.stacks.push(Stack::ball(126.0,177.0,12.0,true));
        scene.gesture(Pointer{x:127.0,y:170.0,dx:1.0,visible:true,down:true,..Pointer::default()},1.0/60.0);
        scene.gesture(Pointer{x:128.0,y:170.0,dx:1.0,visible:true,release:true,..Pointer::default()},1.0/60.0);
        assert!(!scene.stacks[0].thrown);
        assert!(!scene.stacks[0].held);
    }

    #[test]
    fn flying_ball_breaks_a_snowman_and_removes_its_garland() {
        let mut scene = Scene::new(720,420,439);
        scene.set_layout(&[]);
        scene.studio_snowman(300.0,419.0,1);
        scene.studio_snowman(448.0,419.0,1);
        assert_eq!(scene.garlands().count(),1);
        let mut ball = Stack::ball(238.0,370.0,13.0,false);
        ball.thrown = true;
        ball.vx = 940.0;
        scene.stacks.push(ball);
        scene.move_projectiles(0.10);
        assert_eq!(scene.stacks.len(),1);
        assert_eq!(scene.stacks[0].x,448.0);
        assert_eq!(scene.garlands().count(),0);
        assert_eq!(scene.chunks.len(),40);
    }

    #[test]
    fn window_edge_intercepts_a_fast_snowball_before_the_snowman() {
        let mut scene = Scene::new(720,420,452);
        let window = Obstacle::new(28,Rect::new(254,180,405,380),Ledge::Window).rounded(10);
        scene.set_layout(&[window]);
        scene.studio_snowman(355.0,419.0,1);
        let mut ball = Stack::ball(191.0,370.0,12.0,false);
        ball.thrown = true;
        ball.vx = 1020.0;
        scene.stacks.push(ball);
        scene.move_projectiles(0.10);
        assert_eq!(scene.stacks.len(),1);
        assert_eq!(scene.stacks[0].count,3);
        assert_eq!(scene.chunks.len(),10);
        assert!(scene.chunks.iter().all(|chunk|chunk.x<window.rect.x0 as f32));
    }

    #[test]
    fn rounding_distinguishes_a_corner_brush_from_an_impact() {
        let window = Obstacle::new(19,Rect::new(50,50,175,140),Ledge::Window).rounded(16);
        assert!(window_impact(window,(30.0,43.0),(52.0,43.0),7.0).is_none());
        assert!(window_impact(window,(30.0,43.0),(80.0,43.0),8.0).is_some());
        assert!(window_impact(window,(20.0,85.0),(150.0,85.0),8.0).is_some());
    }
}
