use crate::draw::{Canvas, Damage, Visibility, snow};
use crate::settings::Effects;
use crate::snow::{Ledge, Obstacle, Pointer, Random, Rect, Scene};
use std::io::{self, Write};
use std::path::Path;
use std::time::Instant;

fn layout(width: i32,height: i32) -> [Obstacle;3] {
    [
        Obstacle::new(2,Rect::new(width*42/100,height*28/100,width*88/100,height*73/100),Ledge::Window).rounded(8),
        Obstacle::new(3,Rect::new(width*56/100,height*39/100,width*96/100,height*86/100),Ledge::Window).rounded(8),
        Obstacle::new(4,Rect::new(0,height-42,width,height),Ledge::Taskbar),
    ]
}

fn prime(scene: &mut Scene,banks: &[Obstacle]) {
    scene.set_layout(banks);
    scene.seed_flakes();
    for bank in &mut scene.banks {
        let max = if bank.kind==Ledge::Window {10.0} else {14.0};
        for i in 0..bank.levels.len() {
            let x = bank.x(i);
            if bank.exposed(i) {
                bank.levels[i] = max*(0.62+0.21*(x*0.017).sin()+0.18*(x*0.053+1.4).sin());
            }
        }
    }
}

fn render(canvas: &mut Canvas<'_>,scene: &Scene) {
    canvas.damage.begin(canvas.pixels);
    snow(canvas,scene);
}

pub fn benchmark(path: &Path) -> io::Result<()> {
    let mut report = String::new();
    for (width,height) in [(1920,1080),(2560,1440),(3840,2160)] {
        let windows = layout(width,height);
        let mut scene = Scene::new(width,height,0x4bec);
        prime(&mut scene,&windows);
        scene.studio_snowman(width as f32*0.25,(height-51) as f32,4);
        scene.plow_now();
        let mut pixels = vec![0u32;(width*height) as usize];
        let mut damage = Damage::new(width,height);
        let mut visible = Visibility::new(width,height);
        visible.update(width,&scene.obstacles);
        let mut canvas = Canvas{pixels:&mut pixels,damage:&mut damage,visibility:&visible};
        let mut samples = Vec::with_capacity(600);
        let mut max_flakes = 0;
        for i in 0..640 {
            let started = Instant::now();
            let pointer = Pointer {x:480.0+(i as f32*0.021).sin()*260.0,y:height as f32*0.56,
                                   dx:5.0,dy:2.0,visible:true,..Pointer::default()};
            scene.step(1.0/30.0,pointer);
            render(&mut canvas,&scene);
            std::hint::black_box(&canvas.pixels);
            if i>=40 { samples.push(started.elapsed().as_secs_f64()*1000.0); }
            max_flakes = max_flakes.max(scene.flakes.len());
        }
        samples.sort_unstable_by(f64::total_cmp);
        let p95 = samples[samples.len()*95/100];
        let mean = samples.iter().sum::<f64>()/samples.len() as f64;
        report.push_str(&format!(
            "{}x{}: frame mean {:.3} ms; p95 {:.3} ms; buffer {:.2} MiB; peak {} flakes\n",
            width,height,mean,p95,pixels.len() as f64*4.0/1_048_576.0,max_flakes,
        ));
    }
    std::fs::write(path,report)
}

pub fn benchmark_effects(path: &Path) -> io::Result<()> {
    let (width,height) = (2560,1440);
    let windows = layout(width,height);
    let mut report = String::new();
    for enabled in [false,true] {
        let mut scene = Scene::new(width,height,0x4bec);
        scene.set_effects(Effects{tracks:enabled,gusts:enabled,..Effects::default()});
        prime(&mut scene,&windows);
        scene.studio_snowman(width as f32*0.25,(height-51) as f32,4);
        let mut pixels = vec![0u32;(width*height) as usize];
        let mut damage = Damage::new(width,height);
        let mut visibility = Visibility::new(width,height);
        visibility.update(width,&scene.obstacles);
        let mut canvas = Canvas{pixels:&mut pixels,damage:&mut damage,visibility:&visibility};
        let mut samples = Vec::with_capacity(640);
        let mut last_x = 1200.0;
        let mut max_tracks = 0;
        let mut gust_frames = 0;
        for i in 0..680 {
            if i==42 || i==305 { scene.studio_start_gust(); }
            let x = 1200.0+(i as f32*0.017).sin()*920.0;
            let pointer = Pointer {x,y:height as f32-48.5,dx:x-last_x,visible:true,..Pointer::default()};
            last_x = x;
            let started = Instant::now();
            scene.step(1.0/60.0,pointer);
            render(&mut canvas,&scene);
            std::hint::black_box(&canvas.pixels);
            if i>=40 { samples.push(started.elapsed().as_secs_f64()*1000.0); }
            if scene.gust.abs()>10.0 { gust_frames += 1; }
            max_tracks = max_tracks.max(scene.banks.iter().map(|b|
                b.track_cells().iter().filter(|&&v|v>0).count()
            ).sum::<usize>());
        }
        if enabled != (max_tracks>5 && gust_frames>100) {
            return Err(io::Error::other("The effects stress case did not exercise the requested modes"));
        }
        samples.sort_unstable_by(f64::total_cmp);
        let p95 = samples[samples.len()*95/100];
        let mean = samples.iter().sum::<f64>()/samples.len() as f64;
        report.push_str(&format!(
            "effects={enabled}, mean_ms={mean:.3}, p95_ms={p95:.3}, tracked_cells={max_tracks}, gust_frames={gust_frames}\n",
        ));
    }
    std::fs::write(path,report)
}

pub fn preview(directory: &Path) -> io::Result<()> {
    std::fs::create_dir_all(directory)?;
    let (width,height) = (1140,700);
    let windows = layout(width,height);
    let mut scene = Scene::new(width,height,0xabfe23);
    prime(&mut scene,&windows);
    let accumulated = scene.snow_mass();
    scene.studio_snowman(305.0,649.0,4);
    scene.plow_now();
    for _ in 0..82 { scene.step(1.0/30.0,Pointer::default()); }
    if scene.plow.is_none() || scene.snow_mass()>=accumulated {
        return Err(io::Error::other("The preview snowplow did not clear its ledge"));
    }

    let mut background = vec![0u32;(width*height) as usize];
    wallpaper(&mut background,width,height,&windows);
    let mut pixels = vec![0;(width*height) as usize];
    let mut damage = Damage::new(width,height);
    let mut visible = Visibility::new(width,height);
    visible.update(width,&scene.obstacles);
    let mut canvas = Canvas{pixels:&mut pixels,damage:&mut damage,visibility:&visible};
    render(&mut canvas,&scene);
    save(&directory.join("desktop-snow.ppm"),&background,&pixels,width,height)?;

    let hit = Pointer{x:356.0,y:611.0,dx:96.0,dy:0.0,visible:true,..Pointer::default()};
    scene.step(1.0/30.0,hit);
    if !scene.stacks.is_empty() || scene.chunks.len()<24 {
        return Err(io::Error::other("The preview snowman did not break on impact"));
    }
    for _ in 0..7 { scene.step(1.0/30.0,Pointer::default()); }
    let mut canvas = Canvas{pixels:&mut pixels,damage:&mut damage,visibility:&visible};
    render(&mut canvas,&scene);
    save(&directory.join("desktop-snow-impact.ppm"),&background,&pixels,width,height)?;

    let mut scene = Scene::new(width,height,0x7d4be);
    prime(&mut scene,&windows);
    scene.studio_snowman(305.0,649.0,4);
    scene.studio_start_gust();
    for i in 0..105 {
        let x = 126.0+i as f32*2.7;
        scene.step(1.0/60.0,Pointer{x,y:653.5,dx:2.7,visible:true,..Pointer::default()});
    }
    let mut canvas = Canvas{pixels:&mut pixels,damage:&mut damage,visibility:&visible};
    render(&mut canvas,&scene);
    save(&directory.join("desktop-snow-effects.ppm"),&background,&pixels,width,height)
}

fn save(path: &Path,background: &[u32],overlay: &[u32],width: i32,height: i32) -> io::Result<()> {
    let mut file = io::BufWriter::new(std::fs::File::create(path)?);
    write!(file,"P6\n{width} {height}\n255\n")?;
    let mut row = Vec::with_capacity(width as usize*3);
    for (under,over) in background.chunks(width as usize).zip(overlay.chunks(width as usize)) {
        row.clear();
        for (&background,&overlay) in under.iter().zip(over) {
            let alpha = overlay>>24;
            for shift in [16,8,0] {
                let source = (overlay>>shift)&255;
                let below = (background>>shift)&255;
                row.push((source+(below*(255-alpha)+127)/255).min(255) as u8);
            }
        }
        file.write_all(&row)?;
    }
    file.flush()
}

fn wallpaper(pixels: &mut [u32],width: i32,height: i32,windows: &[Obstacle]) {
    for y in 0..height {
        for x in 0..width {
            let horizon = y as f32/height as f32;
            let light = ((x as f32-width as f32*0.34).powi(2)/(width as f32*0.66).powi(2)
                +(y as f32-height as f32*0.44).powi(2)/(height as f32*0.54).powi(2)).min(1.0);
            let wash = (1.0-light).powi(2);
            let r = (8.0+10.0*horizon+29.0*wash) as u32;
            let g = (18.0+20.0*horizon+32.0*wash) as u32;
            let b = (32.0+32.0*horizon+53.0*wash) as u32;
            pixels[(y*width+x) as usize] = 0xff00_0000|(r<<16)|(g<<8)|b;
        }
    }
    let mut damage = Damage::new(width,height);
    let visible = Visibility::new(width,height);
    let mut art = Canvas{pixels,damage:&mut damage,visibility:&visible};
    let mut rng = Random::new(0x5dda713bc);
    for _ in 0..95 {
        let x = rng.range(16.0,width as f32-8.0);
        let y = rng.range(0.0,height as f32*0.56);
        let r = rng.range(0.21,0.84);
        art.oval(x,y,r,r,[198,226,250],rng.range(27.0,136.0) as u8);
    }
    let moon = (width as f32*0.27,height as f32*0.225);
    for i in (0..20).rev() {
        let r = 24.0+i as f32*2.7;
        art.oval(moon.0,moon.1,r,r,[162,201,246],(24-i) as u8);
    }
    art.oval(moon.0,moon.1,19.5,19.5,[222,240,255],246);
    for (row,color) in [[44,76,108],[31,60,89],[20,45,65],[14,34,50]].into_iter().enumerate() {
        for _ in 0..39 {
            let x = rng.range(-32.0,width as f32+15.0);
            let ground = height as f32*(0.72+row as f32*0.075)+rng.range(-29.0,17.0);
            let tall = rng.range(46.0,156.0)*(0.72+0.22*row as f32);
            tree(&mut art,x,ground,tall,color,&mut rng);
        }
    }
    for obstacle in windows.iter().take(2).rev() {
        let r = obstacle.rect;
        for i in (1..=16).rev() {
            art.rect(Rect::new(r.x0-i,r.y0-i/2,r.x1+i,r.y1+i+8),[2,10,19],8);
        }
        art.shape(*obstacle,r,[43,67,86],255);
        let content = Rect::new(r.x0+1,r.y0+1,r.x1-1,r.y1-1);
        let inner = Obstacle::new(0,content,Ledge::Window).rounded(7);
        art.shape(inner,Rect::new(r.x0,r.y0,r.x1,r.y0+33),[37,62,81],255);
        art.shape(inner,Rect::new(r.x0,r.y0+33,r.x1,r.y1),[19,35,51],255);
        for j in 0..3 {
            let x = r.x1 as f32-15.0-j as f32*11.0;
            art.oval(x,r.y0 as f32+16.0,2.4,2.4,[152,180,197],162);
        }
        for row in 0..6 {
            let y = r.y0+59+row*23;
            let w =  value_width(&mut rng,r.width()-60);
            art.rect(Rect::new(r.x0+21,y,r.x0+21+w,y+3),[72,106,129],156);
        }
    }
    let top = height-42;
    art.rect(Rect::new(0,top,width,height),[11,26,40],251);
    art.rect(Rect::new(0,top,width,top+1),[76,106,133],166);
    for i in -3..=3 {
        let x = width/2+i*41;
        art.oval(x as f32,(height-20) as f32,9.0,9.0,[51,90,116],208);
        art.rect(Rect::new(x-3,height-23,x+4,height-16),[144,193,213],211);
    }
}

fn value_width(rng: &mut Random,available: i32) -> i32 {
    (available as f32*rng.range(0.26,0.87)) as i32
}

fn tree(art: &mut Canvas<'_>,x: f32,ground: f32,height: f32,color: [u8;3],rng: &mut Random) {
    let tip = ground-height;
    art.line((x,tip),(x,ground),height*0.022,color,255);
    for level in 0..14 {
        let offset = height*(level as f32+1.0)/15.0;
        let y = tip+offset;
        let width = offset*(0.14+rng.range(0.025,0.092));
        art.line((x,y-height*0.022),(x-width,y+height*0.090),height*0.046,color,255);
        art.line((x,y-height*0.015),(x+width*rng.range(0.78,1.08),y+height*0.084),height*0.042,color,255);
    }
}
