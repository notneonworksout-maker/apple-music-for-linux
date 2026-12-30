//! Native Lumen v4 instrument renderer. Same Cairo scene for GtkDrawingArea
//! and reproducible offscreen PNGs; no HTML/WebView or playback engine.
use am_core::frontend::{FrontendSnapshot, SessionPhase, SourceConfidence};
use gtk4::cairo::{Context, FontSlant, FontWeight, Format, ImageSurface, LinearGradient, RadialGradient};
use serde_json::json;
use std::f64::consts::PI;

pub const W:f64=1440.0;
pub const H:f64=900.0;
const METAL:u32=0xC7D4CB;
const INK:u32=0x163436;
const PETROL:u32=0x17393D;
const LCD:u32=0x17362F;
const PHOSPHOR:u32=0xD5F6B8;
const MUTED:u32=0x67847A;
const ORANGE:u32=0xE07B36;

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Mode{Deck,Archive,Tapes,Signal,Profile,History}
#[derive(Clone,Copy,Debug,PartialEq,Eq,serde::Serialize,serde::Deserialize)]
pub enum Motion{Full,High,Economy,Reduced}
impl Motion{
    pub fn interval(self)->f64{match self{Self::Full=>1.0/60.0,Self::High=>1.0/120.0,Self::Economy=>1.0/30.0,Self::Reduced=>f64::INFINITY}}
}
#[derive(Clone,Copy,Debug,PartialEq,Eq,serde::Serialize,serde::Deserialize)]
pub enum ArchiveView{Shelf,Wave,Terminal}
#[derive(Clone,Debug,PartialEq)]
pub enum Action {
    Mode(Mode), OpenCase, Motion, Album(usize), Login, Discover, SelectBrowser(String), Confirm, Disconnect,
    EditProfile, EditTape, SearchArchive, ClearSearch, ArchiveView(ArchiveView), RefreshHistory, Previous, Next, Seek(f64), Volume(f64), VolumeDial, Toggle,
}
#[derive(Clone,Copy,Debug)]
pub struct Rect{pub x:f64,pub y:f64,pub w:f64,pub h:f64}
impl Rect{
    pub fn new(x:f64,y:f64,w:f64,h:f64)->Self{Self{x,y,w,h}}
    pub fn contains(&self,x:f64,y:f64)->bool{x>=self.x&&x<=self.x+self.w&&y>=self.y&&y<=self.y+self.h}
}
#[derive(Clone)]
pub struct Hit{pub rect:Rect,pub action:Action,pub enabled:bool}

pub struct Album {pub title:&'static str,pub artist:&'static str,pub kind:&'static str,pub tracks:&'static[(&'static str,u32)]}
pub const ALBUMS:[Album;9]=[
    Album{title:"Blue Reverie",artist:"North Window",kind:"Album",tracks:&[("New Light",278),("Falling Through",241),("A Place Between",326),("Blue Reverie",294),("Low Tide",254),("Half Asleep",199),("Distant Signals",291),("Last Morning",325)]},
    Album{title:"Red Letters",artist:"Violet District",kind:"Album",tracks:&[("Neon Rain",242),("Red Letters",226),("Velvet Streets",271),("In The Dark",297),("Nightcall",231),("No Return",314)]},
    Album{title:"Sunworn",artist:"The Farfields",kind:"Album",tracks:&[("Highway",233),("Dust",274),("Golden Hour",288),("Mile 84",254),("Open Sky",301)]},
    Album{title:"Concrete Dreams",artist:"Morrow",kind:"Single",tracks:&[("Concrete Dreams",256),("Concrete Dreams (Reprise)",168)]},
    Album{title:"Understory",artist:"Fern Static",kind:"Album",tracks:&[("Understory",267),("Soft Moss",243),("The Clearing",312),("Night Bloom",293),("Rain Forms",261)]},
    Album{title:"Soft Machine",artist:"Phase Garden",kind:"Single",tracks:&[("Soft Machine",222),("Chrome Garden",184)]},
    Album{title:"Nocturne FM",artist:"Local mixtapes",kind:"Mixtape",tracks:&[("Moon Signal",248),("Sleeping City",265),("First Snow",284),("Silent Transmission",316)]},
    Album{title:"Lover's Static",artist:"Iris Vale",kind:"Album",tracks:&[("Rosewater",232),("Quiet Room",268),("Lover's Static",302),("Paper Heart",211),("Ashes",290)]},
    Album{title:"Terminal Green",artist:"Circuit Youth",kind:"Single",tracks:&[("Terminal Green",240),("Frequency Shift",248)]},
];

#[derive(Clone,PartialEq,serde::Deserialize)]
pub struct LocalObservation{
    pub title:String,pub artist:String,pub album:String,pub observed_secs:f64,pub observed_at:i64,
}
#[derive(Clone,PartialEq)]
pub struct Model {
    pub mode:Mode,pub motion:Motion,pub selected:usize,pub open:f64,pub target_open:bool,pending_album:Option<usize>,
    pub rotation:f64,pub tilt:f64,pub tilt_target:f64,pub status:FrontendSnapshot,pub fixture:bool,
    pub browsers:Vec<String>,pub browser_choice:Option<String>,pub feedback:String,pub local_profile:String,pub archive_view:ArchiveView,pub archive_query:String,pub tape_label:String,pub tape_side:String,pub history:Vec<LocalObservation>,pub history_message:String,
}
impl Default for Model{
    fn default()->Self{Self{mode:Mode::Deck,motion:Motion::Full,selected:0,open:1.0,target_open:true,pending_album:None,
        rotation:0.0,tilt:0.0,tilt_target:0.0,status:FrontendSnapshot::from_browser_status(&json!({})),fixture:false,
        browsers:vec![],browser_choice:None,feedback:"Open Apple Music and select an active media session.".into(),local_profile:"Lumen listener".into(),archive_view:ArchiveView::Shelf,archive_query:String::new(),tape_label:"Nocturne FM".into(),tape_side:"A · STEREO".into(),history:vec![],history_message:"Refresh to load local observations.".into()}}
}
impl Model{
    pub fn preview(profile:bool)->Self{
        let mut m=Self::default();m.fixture=true;
        m.status=FrontendSnapshot::from_browser_status(&json!({
            "selected":"org.mpris.MediaPlayer2.firefox.fixture", "source_confirmed":true,"source_other":false,"can_control":true,"selection_id":"00000000000000000000000000000001",
            "capabilities":{"play":true,"pause":true,"toggle":true,"stop":true,"next":true,"previous":true,"seek":true,"volume":true},
            "track":{"id":"/fixture/track/1","title":"New Light","artist":"North Window","album":"Blue Reverie","duration_secs":278.0,"position_secs":74.0,"status":"Playing","volume":0.72}
        }));
        m.rotation=0.65;m.feedback="Synthetic daemon fixture — not live Apple Music playback".into();
        if profile{m.mode=Mode::Profile;m.browsers=vec!["org.mpris.MediaPlayer2.firefox.fixture".into()];m.browser_choice=m.browsers.first().cloned();}
        m
    }
    pub fn archive_results(&self)->Vec<usize>{
        let q=self.archive_query.trim().to_lowercase();
        ALBUMS.iter().enumerate().filter(|(_,a)|q.is_empty()||a.title.to_lowercase().contains(&q)||a.artist.to_lowercase().contains(&q)||a.kind.to_lowercase().contains(&q)).map(|(i,_)|i).collect()
    }
    pub fn ready(&self)->bool{self.status.phase==SessionPhase::Ready&&self.status.can_control&&self.status.selection_id.is_some()}
    pub fn playing(&self)->bool{self.ready()&&self.status.track.as_ref().map(|t|t.status=="Playing").unwrap_or(false)}
    pub fn animation_active(&self)->bool{
        self.motion!=Motion::Reduced&&(self.pending_album.is_some()||(self.open-if self.target_open{1.0}else{0.0}).abs()>0.001||
            (self.tilt-self.tilt_target).abs()>0.001||(self.mode==Mode::Deck&&self.open>0.01&&self.playing()))
    }
    pub fn select_album(&mut self,index:usize){
        if index>=ALBUMS.len(){return}
        self.mode=Mode::Deck;
        if self.motion==Motion::Reduced||self.open<=0.001{
            self.selected=index;self.pending_album=None;self.target_open=true;
            if self.motion==Motion::Reduced{self.advance(0.0);}
        }else if index!=self.selected{
            self.pending_album=Some(index);self.target_open=false;
        }else{
            self.pending_album=None;self.target_open=true;
        }
    }
    pub fn toggle_case(&mut self){
        self.pending_album=None;self.target_open=!self.target_open;
        if self.motion==Motion::Reduced{self.advance(0.0);}
    }
    pub fn advance(&mut self,dt:f64){
        let target=if self.target_open{1.0}else{0.0};
        if self.motion==Motion::Reduced{
            if let Some(next)=self.pending_album.take(){self.selected=next;self.target_open=true;}
            self.open=if self.target_open{1.0}else{0.0};self.tilt=0.0;return
        }
        let dt=dt.clamp(0.0,0.1);
        let step=dt/0.85;
        self.open=if self.open<target{(self.open+step).min(target)}else{(self.open-step).max(target)};
        if self.open==0.0{
            if let Some(next)=self.pending_album.take(){self.selected=next;self.target_open=true;}
        }
        self.tilt+=(self.tilt_target-self.tilt)*(dt*14.0).min(1.0);
        if (self.tilt-self.tilt_target).abs()<0.001{self.tilt=self.tilt_target}
        if self.mode==Mode::Deck&&self.open>0.01&&self.playing(){self.rotation=(self.rotation+dt*2.0*PI/5.0)%(2.0*PI)}
    }
}

pub struct Assets{covers:ImageSurface,cassette:ImageSurface,live_art:std::cell::RefCell<Option<ImageSurface>>,art_revision:std::cell::Cell<u64>}
fn surface_from_bytes(bytes:&[u8],max:Option<u32>)->anyhow::Result<ImageSurface>{
    let mut img=image::load_from_memory(bytes)?;
    if let Some(n)=max{img=img.thumbnail(n,n);}
    let raw=img.to_rgba8();let(w,h)=raw.dimensions();
    let mut out=ImageSurface::create(Format::ARgb32,w as i32,h as i32)?;
    let stride=out.stride() as usize;
    {let mut data=out.data()?;for y in 0..h as usize{for x in 0..w as usize{
        let p=raw.get_pixel(x as u32,y as u32);let i=y*stride+x*4;
        data[i]=p[2];data[i+1]=p[1];data[i+2]=p[0];data[i+3]=255;
    }}}
    out.mark_dirty();Ok(out)
}
impl Assets {
    pub fn load()->anyhow::Result<Self>{Ok(Self{
        covers:surface_from_bytes(include_bytes!("../../../assets/lumen-v4/covers.png"),None)?,
        cassette:surface_from_bytes(include_bytes!("../../../assets/lumen-v4/cassette.jpg"),Some(620))?,
        live_art:std::cell::RefCell::new(None),art_revision:std::cell::Cell::new(0),
    })}
    pub fn replace_live_art(&self,img:Option<image::RgbImage>){
        let new=img.and_then(|img|{
            let (w,h)=img.dimensions();
            let mut out=ImageSurface::create(Format::Rgb24,w as i32,h as i32).ok()?;
            let stride=out.stride()as usize;
            {let mut d=out.data().ok()?;for y in 0..h as usize{for x in 0..w as usize{
                let p=img.get_pixel(x as u32,y as u32);let i=y*stride+x*4;d[i]=p[2];d[i+1]=p[1];d[i+2]=p[0];d[i+3]=255;
            }}}
            out.mark_dirty();Some(out)
        });
        *self.live_art.borrow_mut()=new;
        self.art_revision.set(self.art_revision.get().wrapping_add(1));
    }
}
fn color(c:&Context,v:u32){c.set_source_rgb(((v>>16)&255)as f64/255.0,((v>>8)&255)as f64/255.0,(v&255)as f64/255.0);}
fn rgb(v:u32)->(f64,f64,f64){(((v>>16)&255)as f64/255.0,((v>>8)&255)as f64/255.0,(v&255)as f64/255.0)}
fn gradient(c:&Context,r:Rect,a:u32,b:u32){
    let g=LinearGradient::new(r.x,r.y,r.x,r.y+r.h);let(r1,g1,b1)=rgb(a);let(r2,g2,b2)=rgb(b);
    g.add_color_stop_rgb(0.0,r1,g1,b1);g.add_color_stop_rgb(1.0,r2,g2,b2);
    let _=c.set_source(&g);
}
fn rounded(c:&Context,r:Rect,rad:f64){
    let k=rad.min(r.h/2.0).min(r.w/2.0).max(0.0);
    c.new_sub_path();c.arc(r.x+r.w-k,r.y+k,k,-PI/2.0,0.0);
    c.arc(r.x+r.w-k,r.y+r.h-k,k,0.0,PI/2.0);c.arc(r.x+k,r.y+r.h-k,k,PI/2.0,PI);
    c.arc(r.x+k,r.y+k,k,PI,3.0*PI/2.0);c.close_path();
}
fn fill(c:&Context,r:Rect,v:u32,rad:f64){rounded(c,r,rad);color(c,v);let _=c.fill();}
fn stroke(c:&Context,r:Rect,v:u32,rad:f64,width:f64){rounded(c,r,rad);color(c,v);c.set_line_width(width);let _=c.stroke();}
fn gradfill(c:&Context,r:Rect,a:u32,b:u32,rad:f64){rounded(c,r,rad);gradient(c,r,a,b);let _=c.fill();}
fn line(c:&Context,x:f64,y:f64,x2:f64,y2:f64,v:u32,w:f64){color(c,v);c.set_line_width(w);c.move_to(x,y);c.line_to(x2,y2);let _=c.stroke();}
fn text(c:&Context,x:f64,y:f64,s:&str,size:f64,v:u32,bold:bool,mono:bool){
    c.select_font_face(if mono{"DejaVu Sans Mono"}else{"DejaVu Sans"},FontSlant::Normal,if bold{FontWeight::Bold}else{FontWeight::Normal});
    c.set_font_size(size);color(c,v);c.move_to(x,y);let _=c.show_text(s);
}
fn fit(c:&Context,x:f64,y:f64,s:&str,size:f64,v:u32,bold:bool,maxw:f64){
    c.select_font_face("DejaVu Sans",FontSlant::Normal,if bold{FontWeight::Bold}else{FontWeight::Normal});c.set_font_size(size);
    let mut out=s.to_string();if c.text_extents(&out).map(|e|e.x_advance()>maxw).unwrap_or(false){
        while !out.is_empty()&&c.text_extents(&format!("{out}…")).map(|e|e.x_advance()>maxw).unwrap_or(false){out.pop();}
        out.push('…');
    }
    text(c,x,y,&out,size,v,bold,false);
}
fn center(c:&Context,r:Rect,s:&str,size:f64,v:u32,bold:bool){
    c.select_font_face("DejaVu Sans",FontSlant::Normal,if bold{FontWeight::Bold}else{FontWeight::Normal});c.set_font_size(size);
    let e=c.text_extents(s).ok();let x=r.x+(r.w-e.as_ref().map(|e|e.x_advance()).unwrap_or(0.0))/2.0;
    text(c,x,r.y+r.h/2.0+size*0.34,s,size,v,bold,false);
}
fn button(c:&Context,hits:&mut Vec<Hit>,r:Rect,s:&str,a:Action,enabled:bool,selected:bool){
    fill(c,Rect::new(r.x,r.y+3.0,r.w,r.h),0x576E67,4.0);
    if selected {gradfill(c,r,0x326B66,0x184349,4.0);stroke(c,r,0x143A3D,4.0,1.0)}
    else if enabled{gradfill(c,r,0xEFF5EA,0xA7BCB1,4.0);stroke(c,r,0x6D8F80,4.0,1.0)}
    else{gradfill(c,r,0xB7C4B8,0x92A69B,4.0);stroke(c,r,0x81998D,4.0,1.0)}
    center(c,r,s,13.0,if selected{PHOSPHOR}else if enabled{INK}else{0x61766C},true);
    hits.push(Hit{rect:r,action:a,enabled});
}
fn lcd(c:&Context,r:Rect){
    fill(c,Rect::new(r.x+2.0,r.y+3.0,r.w,r.h),0x758D83,6.0);
    gradfill(c,r,0x526D62,0xA4BAA3,6.0);stroke(c,r,0x4D655B,6.0,2.0);
    let inner=Rect::new(r.x+7.0,r.y+7.0,r.w-14.0,r.h-14.0);
    gradfill(c,inner,0x0C2823,0x284E39,3.0);stroke(c,inner,0x142E25,3.0,2.0);
    line(c,inner.x+3.0,inner.y+2.0,inner.x+inner.w-3.0,inner.y+2.0,0x103A31,2.0);
}
fn art(c:&Context,a:&Assets,index:usize,r:Rect){
    let n=index%9;let side=a.covers.width()as f64/3.0;
    // The owner specifically dislikes stretched artwork: always preserve its square aspect.
    let size=r.w.min(r.h);
    let r=Rect::new(r.x+(r.w-size)/2.0,r.y+(r.h-size)/2.0,size,size);
    let _=c.save();c.rectangle(r.x,r.y,r.w,r.h);c.clip();c.translate(r.x,r.y);c.scale(r.w/side,r.h/side);
    let _=c.set_source_surface(&a.covers,-((n%3)as f64)*side,-((n/3)as f64)*side);let _=c.paint();let _=c.restore();
}
fn live_art(c:&Context,a:&Assets,r:Rect)->bool{
    let image=a.live_art.borrow();let Some(image)=image.as_ref()else{return false};
    let w=image.width()as f64;let h=image.height()as f64;let scale=(r.w/w).min(r.h/h);
    let _=c.save();c.rectangle(r.x,r.y,r.w,r.h);c.clip();
    c.translate(r.x+(r.w-w*scale)/2.0,r.y+(r.h-h*scale)/2.0);c.scale(scale,scale);
    let _=c.set_source_surface(image,0.0,0.0);let _=c.paint();let _=c.restore();true
}
fn cassette(c:&Context,a:&Assets,r:Rect){
    let w=a.cassette.width()as f64;let h=a.cassette.height()as f64;
    let scale=(r.w/w).min(r.h/h);
    let _=c.save();c.translate(r.x+(r.w-w*scale)/2.0,r.y+(r.h-h*scale)/2.0);c.scale(scale,scale);
    let _=c.set_source_surface(&a.cassette,0.0,0.0);let _=c.paint();let _=c.restore();
}
fn tc(secs:f64)->String{let e=secs.max(0.0)as u64;format!("{:02}:{:02}",e/60,e%60)}
fn disc(c:&Context,a:&Assets,m:&Model,x:f64,y:f64,r:f64,real:bool){
    let _=c.save();c.translate(x,y);c.rotate(m.rotation);c.arc(0.0,0.0,r,0.0,2.0*PI);c.clip();
    let g=LinearGradient::new(-r,-r,r,r);
    for (at,v) in [(0.0,0xD6E4D7),(0.18,0x93B5C0),(0.36,0xE3C4C9),(0.52,0xB9C6A3),(0.7,0xC9DBE0),(0.9,0x9FB69D),(1.0,0xE8E4D6)] {
        let(rr,gg,bb)=rgb(v);g.add_color_stop_rgb(at,rr,gg,bb);
    }
    let _=c.set_source(&g);let _=c.paint();
    // Brushed diffraction ring: thin concentric tracks and angular bands
    // rotate as the single physical disc surface.
    for i in 0..48 {
        let angle=i as f64*2.0*PI/48.0;let next=(i+1)as f64*2.0*PI/48.0;
        let hue=[0xB7D7D7,0xB4ADCF,0xE2C1BD,0xC6D7AA,0x9DBDBE,0xE2D3B0][(i/8)%6];
        let (rr,gg,bb)=rgb(hue);c.set_source_rgba(rr,gg,bb,if i%2==0{0.48}else{0.30});
        c.arc(0.0,0.0,r,angle,next);c.arc_negative(0.0,0.0,r*0.62,next,angle);c.close_path();let _=c.fill();
    }
    for i in 0..23{let radius=r*(0.64+i as f64*0.015);c.arc(0.0,0.0,radius,0.0,2.0*PI);
        c.set_source_rgba(0.10,0.22,0.20,if i%2==0{0.13}else{0.06});c.set_line_width(0.6);let _=c.stroke();}
    c.arc(0.0,0.0,r*0.66,0.0,2.0*PI);let _=c.save();c.clip();
    if !real{art(c,a,m.selected,Rect::new(-r,-r,2.0*r,2.0*r));}
    else{gradient(c,Rect::new(-r,-r,2.0*r,2.0*r),0x456A61,0x193A3B);let _=c.paint();live_art(c,a,Rect::new(-r,-r,2.0*r,2.0*r));}
    let _=c.restore();
    for n in [0.9,0.94,0.98,0.79,0.24] {c.arc(0.0,0.0,r*n,0.0,2.0*PI);c.set_source_rgba(0.9,1.0,0.9,0.45);c.set_line_width(1.0);let _=c.stroke();}
    c.arc(0.0,0.0,r*0.18,0.0,2.0*PI);color(c,0xBECFC2);let _=c.fill();
    c.arc(0.0,0.0,r*0.105,0.0,2.0*PI);color(c,0x233E39);let _=c.fill();
    let _=c.restore();
}
fn draw_case(c:&Context,a:&Assets,m:&Model,region:Rect){
    let real=!m.fixture&&m.ready();
    let p=m.open*m.open*(3.0-2.0*m.open);
    let size=region.h.min(region.w*0.48)-34.0;let x=region.x+region.w*0.50-size/2.0+p*size*0.35;
    let y=region.y+(region.h-size)/2.0+5.0;
    let _=c.save();c.translate(x+size/2.0,y+size/2.0);c.rotate(m.tilt*0.055);c.scale(1.0-0.024*m.tilt.abs(),1.0);c.translate(-size/2.0,-size/2.0);
    let tray=Rect::new(0.0,0.0,size,size);
    for i in 0..8 {let n=i as f64; c.set_source_rgba(0.01,0.04,0.05,0.07);
        rounded(c,Rect::new(7.0+n,11.0+n,size+2.0*n,size+2.0*n),7.0+n);let _=c.fill();}
    gradfill(c,tray,0x8CA79A,0x132B30,4.0);stroke(c,tray,0xA6C0AD,4.0,2.0);
    line(c,4.0,4.0,size-4.0,4.0,0xD0DCCC,2.0);line(c,4.0,4.0,4.0,size-4.0,0xB2C6B7,2.0);
    fill(c,Rect::new(8.0,8.0,size-16.0,size-16.0),0x153E3D,3.0);
    for n in 0..10{let yy=12.0+n as f64*(size-24.0)/10.0;line(c,10.0,yy,size-10.0,yy,0x31554B,1.0);}
    let rad=size*0.435;let mid=size/2.0;c.arc(mid,mid,rad+4.0,0.0,2.0*PI);color(c,0x0C2324);let _=c.fill();
    disc(c,a,m,mid,mid,rad,real);
    fill(c,Rect::new(size*0.04,size*0.35,5.0,size*0.3),0xACB9AE,2.0);
    let cosine=(p*145.0_f64.to_radians()).cos();
    let _=c.save();c.scale(cosine.abs().max(0.015),1.0);
    if cosine<0.0{c.translate(-size,0.0);}
    let lid=Rect::new(0.0,0.0,size,size);
    gradfill(c,lid,0xC7D8CF,0x546D65,4.0);
    if !real{
        art(c,a,m.selected,Rect::new(10.0,10.0,size-20.0,size-20.0));
        let band=Rect::new(10.0,size-64.0,size-20.0,54.0);
        c.set_source_rgba(0.03,0.08,0.10,0.58);c.rectangle(band.x,band.y,band.w,band.h);let _=c.fill();
        fit(c,band.x+8.0,band.y+26.0,ALBUMS[m.selected].title,16.0,0xF1F2E8,true,band.w-16.0);
        fit(c,band.x+8.0,band.y+43.0,ALBUMS[m.selected].artist,10.0,0xCFDED4,false,band.w-16.0);
    }
    else{lcd(c,Rect::new(10.0,10.0,size-20.0,size-20.0));live_art(c,a,Rect::new(10.0,10.0,size-20.0,size-20.0));}
    if cosine<0.0{c.set_source_rgba(0.06,0.14,0.13,0.38);c.rectangle(10.0,10.0,size-20.0,size-20.0);let _=c.fill();}
    stroke(c,lid,0x9BAD9E,4.0,4.0);fill(c,Rect::new(0.0,0.0,7.0,size),0x263D38,1.0);
    if real&&a.live_art.borrow().is_none(){
        let name=m.status.track.as_ref().map(|t|t.album.as_str()).filter(|s|!s.is_empty()).unwrap_or("APPLE MUSIC");
        fit(c,20.0,size*0.6,name,18.0,PHOSPHOR,true,size-40.0);
        text(c,20.0,size*0.7,"LIVE SESSION",11.0,PHOSPHOR,true,true);
    }
    let _=c.restore();let _=c.restore();
}

fn render_base(c:&Context,a:&Assets,m:&Model,width:f64,height:f64,draw_dynamic:bool)->Vec<Hit>{
    let mut hits=Vec::new();color(c,0x13272B);let _=c.paint();
    let scale=(width/W).min(height/H);let _=c.save();
    c.translate((width-W*scale)/2.0,(height-H*scale)/2.0);c.scale(scale,scale);
    let chassis=Rect::new(13.0,13.0,W-26.0,H-26.0);gradfill(c,chassis,0xE2E8DD,0xA7BBB1,12.0);stroke(c,chassis,0xE5EEE4,12.0,2.0);
    for i in 0..170{let yy=19.0+i as f64*5.0;c.set_source_rgba(0.04,0.14,0.12,0.025);c.set_line_width(0.6);c.move_to(20.0,yy);c.line_to(W-20.0,yy);let _=c.stroke();}
    let header=Rect::new(20.0,20.0,W-40.0,67.0);gradfill(c,header,0xEDF3E8,0xACBFB4,7.0);stroke(c,header,0x798F83,7.0,1.0);
    c.arc(51.0,53.0,21.0,0.0,2.0*PI);color(c,0x3F746C);let _=c.fill();c.arc(51.0,53.0,12.0,0.0,2.0*PI);color(c,0xC9DCCD);let _=c.fill();c.arc(51.0,53.0,5.0,0.0,2.0*PI);color(c,PETROL);let _=c.fill();
    text(c,82.0,52.0,"L U M E N",23.0,INK,true,false);text(c,84.0,68.0,"M U S I C   /   01",9.0,0x47675E,true,true);
    lcd(c,Rect::new(365.0,28.0,600.0,51.0));
    for (i,(mode,label)) in [(Mode::Deck,"◉ LISTENING"),(Mode::Archive,"▥ ARCHIVE"),(Mode::Tapes,"▣ MIXTAPES"),(Mode::Signal,"≋ SIGNAL")].into_iter().enumerate(){
        button(c,&mut hits,Rect::new(374.0+i as f64*146.0,35.0,139.0,35.0),label,Action::Mode(mode),true,m.mode==mode);
    }
    button(c,&mut hits,Rect::new(984.0,36.0,119.0,33.0),match m.motion{Motion::Full=>"MOTION 60",Motion::High=>"MOTION 120",Motion::Economy=>"ECO 30",Motion::Reduced=>"MOTION OFF"},Action::Motion,true,false);
    button(c,&mut hits,Rect::new(1115.0,36.0,122.0,33.0),"APPLE SIGN IN",Action::Login,true,false);
    button(c,&mut hits,Rect::new(1248.0,36.0,164.0,33.0),"PROFILE / SETTINGS",Action::Mode(Mode::Profile),true,m.mode==Mode::Profile);
    let active=m.ready();
    let state_tag=if m.fixture{"SYNTHETIC BACKEND FIXTURE"}else if active&&m.status.source==SourceConfidence::ApplePageReported{"APPLE PAGE REPORTED"}else if active{"BROWSER SESSION • SOURCE UNVERIFIED"}else{"DEMO COLLECTION • NOT CONNECTED"};
    let status_color=if active&&!m.fixture{PHOSPHOR}else{0xE2AE65};
    if m.mode==Mode::Deck{
        let heading=Rect::new(30.0,99.0,825.0,88.0);lcd(c,heading);
        text(c,49.0,121.0,"● COLLECTION / OPTICAL DECK",11.0,ORANGE,true,true);
        let (title,artist)=if active&&!m.fixture{let t=m.status.track.as_ref().unwrap();(if t.album.is_empty(){t.title.as_str()}else{t.album.as_str()},t.artist.as_str())}else{(ALBUMS[m.selected].title,ALBUMS[m.selected].artist)};
        fit(c,49.0,157.0,title,31.0,PHOSPHOR,true,620.0);fit(c,50.0,173.0,artist,12.0,0x9AC7AA,false,620.0);
        text(c,887.0,123.0,state_tag,12.0,PETROL,true,true);
        button(c,&mut hits,Rect::new(1238.0,143.0,170.0,34.0),if m.target_open{"CLOSE CASE"}else{"OPEN CASE"},Action::OpenCase,true,false);
        let region=Rect::new(30.0,198.0,825.0,354.0);fill(c,region,0x506D62,7.0);stroke(c,region,0xA6B8A7,7.0,3.0);
        let well=Rect::new(region.x+8.0,region.y+8.0,region.w-16.0,region.h-16.0);
        rounded(c,well,7.0);let g=RadialGradient::new(well.x+well.w*0.48,well.y+well.h*0.45,5.0,well.x+well.w*0.48,well.y+well.h*0.45,well.w*0.55);
        g.add_color_stop_rgb(0.0,0.24,0.47,0.42);g.add_color_stop_rgb(1.0,0.06,0.16,0.20);let _=c.set_source(&g);let _=c.fill();
        stroke(c,well,PETROL,7.0,2.0);text(c,55.0,226.0,"OPTICAL TRANSPORT",12.0,0xA5C9BB,true,true);
        c.arc(768.0,222.0,5.0,0.0,2.0*PI);color(c,if m.playing(){PHOSPHOR}else{ORANGE});let _=c.fill();
        text(c,781.0,225.0,if m.playing(){"ACTIVE"}else{"READY"},10.0,PHOSPHOR,true,true);
        if draw_dynamic{draw_deck_overlay(c,a,m);}
        hits.push(Hit{rect:Rect::new(260.0,236.0,390.0,282.0),action:Action::OpenCase,enabled:true});
        let panel=Rect::new(869.0,198.0,541.0,354.0);gradfill(c,panel,0xAABCB0,0xCED9CD,6.0);stroke(c,panel,0x68887C,6.0,2.0);
        lcd(c,Rect::new(882.0,211.0,515.0,73.0));
        let (elapsed,duration)=m.status.track.as_ref().map(|t|(t.position_secs,t.duration_secs)).unwrap_or((0.0,0.0));
        text(c,900.0,235.0,"TRACK",10.0,0x97B99D,true,true);text(c,900.0,263.0,if active{"--"}else{"01"},23.0,PHOSPHOR,true,true);
        text(c,1007.0,235.0,"ELAPSED",10.0,0x97B99D,true,true);text(c,1007.0,263.0,&tc(elapsed),23.0,PHOSPHOR,true,true);
        text(c,1192.0,235.0,"SIGNAL  •  NO DATA",10.0,0x9EBBA5,true,true);
        for i in 0..16{fill(c,Rect::new(1193.0+i as f64*11.5,247.0,7.0,16.0),0x355646,1.0);}
        text(c,887.0,307.0,if active&&!m.fixture{"Now playing"}else{"Tracklist / reference"},18.0,INK,true,false);
        text(c,889.0,322.0,if active&&!m.fixture{"Native catalog unavailable"}else{"Fictional tracks — visual reference"},10.0,MUTED,false,false);
        if active&&!m.fixture {
            if let Some(t)=&m.status.track{
                fill(c,Rect::new(885.0,337.0,509.0,53.0),0xB4D3AE,4.0);fit(c,899.0,360.0,&t.title,15.0,INK,true,350.0);
                fit(c,899.0,378.0,&t.artist,11.0,MUTED,false,350.0);text(c,1325.0,365.0,&tc(duration),12.0,INK,true,true);
                text(c,892.0,421.0,"Browse the real library & queue in Apple Music.",13.0,MUTED,false,false);
            }
        }else{
            for (i,(name,seconds)) in ALBUMS[m.selected].tracks.iter().take(6).enumerate(){
                let yy=335.0+i as f64*28.0;
                if i==0{fill(c,Rect::new(884.0,yy,510.0,26.0),0xB6D1AD,3.0);}
                text(c,894.0,yy+17.0,&format!("{:02}",i+1),11.0,MUTED,true,true);fit(c,928.0,yy+17.0,name,13.0,INK,i==0,365.0);text(c,1337.0,yy+17.0,&tc(*seconds as f64),11.0,MUTED,false,true);
                line(c,887.0,yy+26.0,1392.0,yy+26.0,0xA6B7A9,0.7);
            }
        }
        text(c,887.0,540.0,"Provider library & queue: browser-owned",11.0,MUTED,false,false);
        shelf(c,a,m,&mut hits,Rect::new(30.0,565.0,1380.0,216.0),false);
    }else if m.mode==Mode::Archive||m.mode==Mode::Tapes{
        lcd(c,Rect::new(30.0,101.0,1380.0,77.0));
        text(c,51.0,128.0,"PHYSICAL MEDIA ARCHIVE",12.0,ORANGE,true,true);
        text(c,51.0,158.0,if m.mode==Mode::Tapes{"Cassette collection"}else{"Your reference collection"},27.0,PHOSPHOR,true,false);
        text(c,1000.0,155.0,"DEMO / NOT APPLE MUSIC LIBRARY",12.0,0xB1CAAF,true,true);
        if m.mode==Mode::Tapes{tape_room(c,a,m,&mut hits);}else{archive_room(c,a,m,&mut hits);}
    }else if m.mode==Mode::History{
        history_room(c,m,&mut hits);
    }else if m.mode==Mode::Signal {
        lcd(c,Rect::new(30.0,101.0,1380.0,77.0));text(c,50.0,130.0,"SIGNAL ROOM / AUDIO ANALYSIS",12.0,ORANGE,true,true);
        text(c,50.0,160.0,"Provider does not expose PCM signal or DSP",25.0,PHOSPHOR,true,false);
        let r=Rect::new(30.0,194.0,1380.0,575.0);lcd(c,r);
        for i in 0..10{let x=100.0+i as f64*132.0;let _r=Rect::new(x,280.0,44.0,350.0);fill(c,_r,0x15362A,4.0);stroke(c,_r,0x3B6952,4.0,1.0);for j in 0..20{fill(c,Rect::new(x+5.0,290.0+j as f64*16.0,34.0,11.0),0x294B37,1.0);}text(c,x+3.0,655.0,["31","62","125","250","500","1k","2k","4k","8k","16k"][i],11.0,0x81AA8B,true,true);}
        text(c,67.0,717.0,"No simulated decibel readings are presented as real audio.",14.0,PHOSPHOR,false,false);
    }else{
        lcd(c,Rect::new(30.0,101.0,1380.0,77.0));text(c,50.0,127.0,"LUMEN / ACCOUNT & SYSTEM",12.0,ORANGE,true,true);
        text(c,50.0,158.0,"Profile & connection",28.0,PHOSPHOR,true,false);
        let p=Rect::new(30.0,194.0,675.0,575.0);gradfill(c,p,0xB5C5B8,0xDAE2D5,8.0);stroke(c,p,0x698B7D,8.0,2.0);
        lcd(c,Rect::new(49.0,213.0,637.0,116.0));
        text(c,70.0,241.0,"APPLE MUSIC ACCOUNT",12.0,ORANGE,true,true);
        text(c,70.0,269.0,"Browser-managed authentication",20.0,PHOSPHOR,true,false);
        text(c,70.0,294.0,"Account name and sign-in state are not exposed to Lumen.",12.0,0xA3C1A6,false,false);
        button(c,&mut hits,Rect::new(50.0,352.0,288.0,45.0),"OPEN APPLE MUSIC / ACCOUNT",Action::Login,true,false);
        button(c,&mut hits,Rect::new(352.0,352.0,325.0,45.0),"FIND ACTIVE BROWSER SESSION",Action::Discover,true,false);
        text(c,56.0,435.0,"Local interface preferences",19.0,INK,true,false);
        button(c,&mut hits,Rect::new(50.0,454.0,212.0,39.0),match m.motion{Motion::Full=>"MOTION: 60",Motion::High=>"MOTION: 120",Motion::Economy=>"MOTION: ECONOMY",Motion::Reduced=>"MOTION: REDUCED"},Action::Motion,true,false);
        text(c,56.0,520.0,"Local profile (not an Apple Account identity)",12.0,INK,true,true);
        fit(c,56.0,545.0,&m.local_profile,17.0,INK,true,340.0);
        button(c,&mut hits,Rect::new(422.0,517.0,255.0,36.0),"EDIT LOCAL PROFILE",Action::EditProfile,true,false);
        text(c,56.0,586.0,"Source confidence",12.0,INK,true,true);
        let source=match m.status.source{SourceConfidence::ApplePageReported=>"Apple Music page URL reported",SourceConfidence::BrowserSelectedUnverified=>"Browser selected; page unverified",SourceConfidence::OtherPage=>"Different media page",SourceConfidence::Unknown=>"No source evidence"};
        fit(c,56.0,610.0,source,15.0,INK,true,600.0);
        text(c,56.0,643.0,"Use the official browser for sign-out and account management.",12.0,MUTED,false,false);
        button(c,&mut hits,Rect::new(50.0,696.0,625.0,42.0),"DISCONNECT LUMEN CONTROLLER",Action::Disconnect,m.ready(),false);
        let q=Rect::new(721.0,194.0,689.0,575.0);lcd(c,q);
        text(c,746.0,230.0,"MEDIA SESSION SELECTOR",13.0,PHOSPHOR,true,true);
        text(c,746.0,254.0,"Choose a browser, then explicitly confirm its active Apple Music page.",12.0,0xACC6AA,false,false);
        if m.browsers.is_empty(){text(c,746.0,311.0,"No browser sessions listed. Open Apple Music and discover again.",13.0,0x93BA9E,false,false);}
        for (i,b) in m.browsers.iter().take(6).enumerate(){
            let row=Rect::new(745.0,280.0+i as f64*47.0,638.0,42.0);
            button(c,&mut hits,row,&format!("{} {}",if m.browser_choice.as_ref()==Some(b){"●"}else{"○"},b),Action::SelectBrowser(b.clone()),true,m.browser_choice.as_ref()==Some(b));
        }
        button(c,&mut hits,Rect::new(745.0,594.0,638.0,47.0),"CONFIRM THIS BROWSER IS PLAYING APPLE MUSIC",Action::Confirm,m.browser_choice.is_some(),false);
        fit(c,746.0,677.0,&m.feedback,12.0,PHOSPHOR,false,625.0);
        fit(c,746.0,703.0,m.status.selected_player.as_deref().unwrap_or("No active selected session"),11.0,0xA0C3A5,false,625.0);
    }
    transport(c,a,m,&mut hits);
    text(c,33.0,885.0,if m.fixture{"LUMEN / OFFSCREEN NATIVE RENDER — SYNTHETIC BACKEND FIXTURE"}else{"LUMEN / NATIVE GTK • BROWSER-MANAGED APPLE MUSIC"},9.0,0x4A665B,true,true);
    fit(c,900.0,885.0,&m.feedback,9.0,INK,false,500.0);
    let _=c.restore();let _=status_color;hits
}
fn draw_deck_overlay(c:&Context,a:&Assets,m:&Model){
    draw_case(c,a,m,Rect::new(55.0,232.0,775.0,290.0));
    text(c,53.0,536.0,"● COMPACT DISC  /  DIGITAL STEREO",11.0,0xB2CEC1,true,true);
    text(c,719.0,536.0,"CLICK / TILT",10.0,0xADC6B6,false,true);
}
pub fn draw_focus(c:&Context,r:Rect,w:f64,h:f64){
    let _=c.save();let scale=(w/W).min(h/H);c.translate((w-W*scale)/2.0,(h-H*scale)/2.0);c.scale(scale,scale);
    stroke(c,Rect::new(r.x-3.0,r.y-3.0,r.w+6.0,r.h+6.0),ORANGE,5.0,2.0);
    let _=c.restore();
}
pub fn render(c:&Context,a:&Assets,m:&Model,w:f64,h:f64)->Vec<Hit>{
    render_base(c,a,m,w,h,true)
}
/// Keep at most one static native-size surface. The moving jewel case is the
/// only overlay re-rendered at animation cadence; backend/state updates
/// invalidate the base. A failed allocation uses the ordinary renderer.
#[derive(Default)]
pub struct SceneCache{entry:Option<(Model,u64,ImageSurface,Vec<Hit>)>,pub rebuilds:u64}
impl SceneCache{
    fn render(&mut self,c:&Context,a:&Assets,m:&Model,w:f64,h:f64)->Vec<Hit>{
        if m.mode!=Mode::Deck{
            self.entry=None;return render(c,a,m,w,h)
        }
        let mut key=m.clone();key.open=0.0;key.rotation=0.0;key.tilt=0.0;key.tilt_target=0.0;key.pending_album=None;
        if self.entry.as_ref().map(|(old,revision,_,_)|old!=&key||*revision!=a.art_revision.get()).unwrap_or(true){
            self.entry=None;
            if let Ok(surface)=ImageSurface::create(Format::ARgb32,W as i32,H as i32){
                if let Ok(context)=Context::new(&surface){
                    let hits=render_base(&context,a,m,W,H,false);
                    if context.status().is_ok(){self.rebuilds+=1;self.entry=Some((key,a.art_revision.get(),surface,hits));}
                }
            }
        }
        let Some((_,_,base,hits))=&self.entry else{return render(c,a,m,w,h)};
        color(c,0x13272B);let _=c.paint();let _=c.save();
        let scale=(w/W).min(h/H);c.translate((w-W*scale)/2.0,(h-H*scale)/2.0);c.scale(scale,scale);
        c.rectangle(0.0,0.0,W,H);c.clip();let _=c.set_source_surface(base,0.0,0.0);let _=c.paint();
        draw_deck_overlay(c,a,m);let _=c.restore();
        hits.clone()
    }
}
pub fn render_cached(cache:&mut SceneCache,c:&Context,a:&Assets,m:&Model,w:f64,h:f64)->Vec<Hit>{
    cache.render(c,a,m,w,h)
}
fn archive_room(c:&Context,a:&Assets,m:&Model,hits:&mut Vec<Hit>){
    let body=Rect::new(30.0,194.0,1380.0,575.0);lcd(c,body);
    let ids=m.archive_results();
    text(c,52.0,225.0,"REFERENCE DISC LIBRARY",12.0,ORANGE,true,true);
    fit(c,52.0,251.0,&format!("{} records  /  {}",ids.len(),if m.archive_query.is_empty(){"All reference records".into()}else{format!("Search: {}",m.archive_query)}),16.0,PHOSPHOR,true,700.0);
    button(c,hits,Rect::new(625.0,211.0,152.0,36.0),"LOCAL HISTORY",Action::Mode(Mode::History),true,false);
    button(c,hits,Rect::new(785.0,211.0,124.0,36.0),"SEARCH",Action::SearchArchive,true,false);
    button(c,hits,Rect::new(917.0,211.0,94.0,36.0),"CLEAR",Action::ClearSearch,!m.archive_query.is_empty(),false);
    for (i,(view,label)) in [(ArchiveView::Wave,"WAVE"),(ArchiveView::Shelf,"SHELF"),(ArchiveView::Terminal,"TERMINAL")].into_iter().enumerate(){
        button(c,hits,Rect::new(1018.0+i as f64*122.0,211.0,116.0,36.0),label,Action::ArchiveView(view),true,m.archive_view==view);
    }
    if ids.is_empty(){center(c,Rect::new(100.0,330.0,1240.0,180.0),"No reference records match.",23.0,PHOSPHOR,true);return;}
    match m.archive_view{
        ArchiveView::Terminal=>{
            for (i,col) in [(0,"NO."),(1,"TITLE"),(2,"ARTIST"),(3,"FORMAT"),(4,"TRACKS")]{text(c,[54.0,125.0,615.0,1085.0,1304.0][i],282.0,col,11.0,0x8EAD99,true,true);}
            for (row,index) in ids.iter().enumerate(){
                let y=292.0+row as f64*46.0;let record=&ALBUMS[*index];let selected=m.selected==*index;
                let r=Rect::new(48.0,y,1343.0,43.0);fill(c,r,if selected{0x53765C}else if row%2==0{0x274B3A}else{0x1C3C31},3.0);
                text(c,58.0,y+27.0,&format!("{:02}",row+1),13.0,0xA1BD9A,true,true);
                fit(c,125.0,y+27.0,record.title,16.0,PHOSPHOR,true,455.0);fit(c,615.0,y+27.0,record.artist,14.0,0xB6D0B0,false,420.0);
                text(c,1085.0,y+27.0,record.kind,12.0,0xA1BD9A,true,true);text(c,1304.0,y+27.0,&record.tracks.len().to_string(),12.0,PHOSPHOR,true,true);
                hits.push(Hit{rect:r,action:Action::Album(*index),enabled:true});
            }
        }
        ArchiveView::Shelf=>{
            for (row,chunk) in ids.chunks(5).enumerate(){
                let y=282.0+row as f64*223.0;
                gradfill(c,Rect::new(52.0,y+173.0,1336.0,12.0),0x6B9883,0x294F42,2.0);
                for (i,index) in chunk.iter().enumerate(){let x=72.0+i as f64*266.0;
                    let r=Rect::new(x,y,169.0,169.0);physical_record(c,a,m,*index,r);
                    fit(c,x,y+203.0,ALBUMS[*index].title,15.0,PHOSPHOR,true,243.0);
                    fit(c,x+181.0,y+79.0,ALBUMS[*index].artist,10.0,0xA5C0A6,false,74.0);
                    hits.push(Hit{rect:Rect::new(x,y,249.0,209.0),action:Action::Album(*index),enabled:true});
                }
            }
        }
        ArchiveView::Wave=>{
            // A deliberately finite depth-fanned collection. Scale affects the entire
            // physical object, never stretches the square art.
            let mid=ids.len().saturating_sub(1) as f64/2.0;
            let spacing=if ids.len()>1{(1140.0/(ids.len()-1)as f64).min(240.0)}else{0.0};
            let mut placements=Vec::new();
            for (i,index) in ids.iter().enumerate(){
                let d=(i as f64-mid).abs();let side=(226.0-d*21.0).max(130.0);
                let center=720.0+(i as f64-mid)*spacing;
                placements.push((d,*index,Rect::new(center-side/2.0,405.0+d*12.0,side,side)));
            }
            placements.sort_by(|a,b|b.0.total_cmp(&a.0));
            for (_,index,r) in placements{
                physical_record(c,a,m,index,r);
                fit(c,r.x,r.y+r.h+24.0,ALBUMS[index].title,12.0,PHOSPHOR,true,r.w);
                hits.push(Hit{rect:Rect::new(r.x,r.y,r.w,r.h+30.0),action:Action::Album(index),enabled:true});
            }
            text(c,66.0,729.0,"WAVE / DEPTH-FANNED RECORDS — SELECT TO OPEN THE OPTICAL DECK",12.0,0x9EBBA5,true,true);
        }
    }
}
fn physical_record(c:&Context,a:&Assets,m:&Model,index:usize,r:Rect){
    fill(c,Rect::new(r.x+7.0,r.y+8.0,r.w,r.h),0x0B2925,4.0);
    gradfill(c,r,0xBCCEC1,0x516D62,4.0);
    if ALBUMS[index].kind=="Mixtape"{cassette(c,a,Rect::new(r.x+5.0,r.y+12.0,r.w-10.0,r.h-24.0));}
    else{art(c,a,index,Rect::new(r.x+9.0,r.y+7.0,r.w-16.0,r.h-14.0));}
    line(c,r.x+4.0,r.y+7.0,r.x+4.0,r.y+r.h-7.0,0xD2E2D5,2.0);
    stroke(c,r,if index==m.selected{ORANGE}else{0x87A394},4.0,if index==m.selected{3.0}else{1.5});
}
fn history_room(c:&Context,m:&Model,hits:&mut Vec<Hit>){
    lcd(c,Rect::new(30.0,101.0,1380.0,77.0));
    text(c,51.0,129.0,"LUMEN / PERSONAL LISTENING DIARY",12.0,ORANGE,true,true);
    text(c,51.0,159.0,"Observed listening history",27.0,PHOSPHOR,true,false);
    let r=Rect::new(30.0,194.0,1380.0,575.0);lcd(c,r);
    fit(c,54.0,228.0,&m.history_message,15.0,PHOSPHOR,true,850.0);
    text(c,54.0,254.0,"Only verified Apple-page playback progress observed while Lumen polls; no remote scrobbles.",12.0,0x9EBAA6,false,false);
    button(c,hits,Rect::new(1113.0,212.0,130.0,35.0),"REFRESH",Action::RefreshHistory,true,false);
    button(c,hits,Rect::new(1251.0,212.0,133.0,35.0),"ARCHIVE",Action::Mode(Mode::Archive),true,false);
    if m.history.is_empty(){
        center(c,Rect::new(80.0,340.0,1280.0,130.0),"No recorded listening observations yet.",23.0,PHOSPHOR,true);
        text(c,101.0,510.0,"After a verified session reports enough playing progress, it is recorded locally.",14.0,0xA7C3AD,false,false);
    }else{
        for (x,heading) in [(57.0,"TRACK"),(475.0,"ARTIST"),(800.0,"ALBUM"),(1108.0,"OBSERVED"),(1230.0,"WHEN")]{text(c,x,286.0,heading,11.0,0x97B69E,true,true);}
        for (i,row) in m.history.iter().take(10).enumerate(){
            let y=297.0+i as f64*43.0;fill(c,Rect::new(49.0,y,1343.0,40.0),if i%2==0{0x294B3A}else{0x1C3C31},3.0);
            fit(c,57.0,y+25.0,&row.title,14.0,PHOSPHOR,true,400.0);fit(c,475.0,y+25.0,&row.artist,13.0,0xBED3B5,false,300.0);
            fit(c,800.0,y+25.0,&row.album,13.0,0xBED3B5,false,290.0);
            text(c,1108.0,y+25.0,&tc(row.observed_secs),12.0,PHOSPHOR,true,true);
            let when=gtk4::glib::DateTime::from_unix_local(row.observed_at).ok().and_then(|v|v.format("%b %d · %H:%M").ok()).map(|s|s.to_string()).unwrap_or_else(||"Unknown".into());
            fit(c,1230.0,y+25.0,&when,11.0,0x9EBAA6,false,150.0);
        }
    }
}
fn tape_room(c:&Context,a:&Assets,m:&Model,hits:&mut Vec<Hit>){
    let r=Rect::new(30.0,194.0,1380.0,575.0);lcd(c,r);
    text(c,55.0,231.0,"LOCAL CASSETTE LABEL WORKSHOP",13.0,ORANGE,true,true);
    fit(c,55.0,268.0,&m.tape_label,27.0,PHOSPHOR,true,600.0);
    text(c,55.0,292.0,"Personal labels are kept locally; this is not an Apple Music playlist.",13.0,0x9EBBA5,false,false);
    let photo=Rect::new(83.0,333.0,698.0,365.0);
    for i in 0..5{fill(c,Rect::new(photo.x+9.0+i as f64*2.0,photo.y+11.0+i as f64*2.0,photo.w,photo.h),0x0D2925,15.0);}
    cassette(c,a,photo);
    let label=Rect::new(224.0,377.0,418.0,67.0);
    gradfill(c,label,0xF2E8CD,0xDCCDA8,4.0);stroke(c,label,0xA99D7E,3.0,1.0);
    fit(c,label.x+14.0,label.y+30.0,&m.tape_label,20.0,0x343B38,true,label.w-28.0);
    fit(c,label.x+14.0,label.y+52.0,&m.tape_side,12.0,0x535C4D,false,label.w-28.0);
    let p=Rect::new(840.0,317.0,539.0,392.0);gradfill(c,p,0xC1D1C3,0x8FA89A,7.0);
    text(c,869.0,356.0,"LABEL MAKER / SIDE A",14.0,INK,true,true);
    lcd(c,Rect::new(863.0,378.0,492.0,114.0));
    text(c,881.0,402.0,"TAPE NAME",10.0,0x9FBEA2,true,true);fit(c,881.0,434.0,&m.tape_label,25.0,PHOSPHOR,true,452.0);
    fit(c,881.0,467.0,&m.tape_side,14.0,0x9FBEA2,false,452.0);
    button(c,hits,Rect::new(863.0,520.0,492.0,45.0),"EDIT LOCAL LABEL",Action::EditTape,true,false);
    button(c,hits,Rect::new(863.0,580.0,492.0,42.0),"INSPECT REFERENCE TRACKLIST",Action::Album(6),true,false);
    text(c,870.0,664.0,"Reference artwork only; playback is browser-owned.",13.0,INK,false,false);
}
fn shelf(c:&Context,a:&Assets,m:&Model,hits:&mut Vec<Hit>,r:Rect,large:bool){
    lcd(c,r);text(c,r.x+18.0,r.y+28.0,"YOUR RECORDS / FICTIONAL REFERENCE",11.0,ORANGE,true,true);
    text(c,r.x+18.0,r.y+52.0,if m.mode==Mode::Tapes{"Mixtapes"}else{"The collection"},20.0,PHOSPHOR,true,false);
    let ids:Vec<usize>=if m.mode==Mode::Tapes{vec![6]}else{(0..ALBUMS.len()).collect()};
    let gap=if large{30.0}else{14.0};let cols=if large{5}else{9};
    let cell=((r.w-40.0-(cols-1)as f64*gap)/cols as f64).min(if large{235.0}else{137.0});
    for (idx,i) in ids.into_iter().enumerate(){
        let x=r.x+21.0+(idx%cols)as f64*(cell+gap);
        let y=r.y+65.0+(idx/cols)as f64*(cell+45.0);
        let h=if large{cell.min(188.0)}else{109.0};
        if y+h+25.0>r.y+r.h {continue}
        let rr=if ALBUMS[i].kind=="Mixtape"{Rect::new(x,y,cell,h)}else{let side=cell.min(h);Rect::new(x+(cell-side)/2.0,y,side,side)};
        fill(c,Rect::new(rr.x+3.0,rr.y+4.0,rr.w,rr.h),0x0C2B23,3.0);
        if ALBUMS[i].kind=="Mixtape"{
            art(c,a,i,Rect::new(x+6.0,y,cell*0.7,h));cassette(c,a,Rect::new(x+6.0,y+h*0.39,cell*0.94,h*0.61));
        }else{art(c,a,i,rr);fill(c,Rect::new(rr.x,rr.y,4.0,rr.h),0x708A7B,1.0);}
        stroke(c,rr,if i==m.selected{ORANGE}else{0x81A797},2.0,if i==m.selected{3.0}else{1.0});
        fit(c,x,y+h+14.0,ALBUMS[i].title,11.0,PHOSPHOR,true,cell);
        fit(c,x,y+h+27.0,ALBUMS[i].artist,9.0,0xA4BEA5,false,cell);
        hits.push(Hit{rect:Rect::new(x,y,cell,h+29.0),action:Action::Album(i),enabled:true});
    }
}
fn transport(c:&Context,a:&Assets,m:&Model,hits:&mut Vec<Hit>){
    let r=Rect::new(30.0,795.0,1380.0,77.0);gradfill(c,r,0xD1DED0,0x92AD9D,6.0);stroke(c,r,0x6E8D7E,6.0,2.0);
    let t=m.status.track.as_ref();let ready=m.ready();
    if m.fixture{art(c,a,m.selected,Rect::new(44.0,806.0,54.0,54.0));}
    else{
        let tile=Rect::new(44.0,806.0,54.0,54.0);lcd(c,tile);
        if !ready||!live_art(c,a,tile){center(c,tile,"◉",24.0,PHOSPHOR,true);}
    }
    let title=t.map(|v|v.title.as_str()).unwrap_or("No selected session");let artist=t.map(|v|v.artist.as_str()).unwrap_or("Apple Music web player");
    fit(c,110.0,824.0,title,15.0,INK,true,320.0);fit(c,110.0,842.0,artist,11.0,MUTED,false,320.0);
    text(c,110.0,858.0,if m.fixture{"FIXTURE"}else if ready{"NOW PLAYING"}else{"NOT CONNECTED"},9.0,0x55776A,true,true);
    let caps=&m.status.capabilities;
    button(c,hits,Rect::new(483.0,806.0,64.0,35.0),"◀|",Action::Previous,ready&&caps.previous,false);
    button(c,hits,Rect::new(554.0,801.0,76.0,43.0),if m.playing(){"❚❚"}else{"▶"},Action::Toggle,ready&&caps.toggle,m.playing());
    button(c,hits,Rect::new(637.0,806.0,64.0,35.0),"|▶",Action::Next,ready&&caps.next,false);
    let (pos,dur)=t.map(|s|(s.position_secs,s.duration_secs)).unwrap_or((0.0,0.0));
    text(c,438.0,858.0,&tc(pos),11.0,INK,true,true);
    let seek=Rect::new(489.0,850.0,390.0,8.0);fill(c,seek,0x547165,4.0);
    let fraction=if dur>0.0{(pos/dur).clamp(0.0,1.0)}else{0.0};
    if fraction>0.0{fill(c,Rect::new(seek.x,seek.y,seek.w*fraction,seek.h),0xA1D09D,4.0);}
    c.arc(seek.x+seek.w*fraction,seek.y+4.0,5.0,0.0,2.0*PI);color(c,ORANGE);let _=c.fill();
    text(c,893.0,858.0,&tc(dur),11.0,INK,true,true);
    // Seek/volume targets hold a sentinel; hit coordinates determine actual fraction.
    hits.push(Hit{rect:Rect::new(seek.x,844.0,seek.w,20.0),action:Action::Seek(0.0),enabled:ready&&caps.seek&&dur>0.0});
    let volume=t.map(|t|t.volume.clamp(0.0,1.0)).unwrap_or(0.0);
    c.arc(1121.0,835.0,30.0,0.0,2.0*PI);color(c,0x607C71);let _=c.fill();
    let grad=RadialGradient::new(1113.0,827.0,2.0,1121.0,835.0,28.0);
    grad.add_color_stop_rgb(0.0,0.93,0.96,0.9);grad.add_color_stop_rgb(1.0,0.48,0.63,0.56);
    let _=c.set_source(&grad);c.arc(1121.0,835.0,26.0,0.0,2.0*PI);let _=c.fill();
    let angle=PI*0.75+volume*PI*1.5;line(c,1121.0,835.0,1121.0+angle.cos()*20.0,835.0+angle.sin()*20.0,INK,3.0);
    hits.push(Hit{rect:Rect::new(1091.0,805.0,60.0,60.0),action:Action::VolumeDial,enabled:ready&&caps.volume});
    lcd(c,Rect::new(1162.0,807.0,119.0,52.0));text(c,1174.0,827.0,"VOLUME",9.0,0xAAC2A8,true,true);
    text(c,1176.0,848.0,&format!("{:02}",(volume*100.0).round()as u32),20.0,PHOSPHOR,true,true);
    let slider=Rect::new(1292.0,830.0,101.0,10.0);fill(c,slider,0x658073,4.0);
    if volume>0.0{fill(c,Rect::new(slider.x,slider.y,slider.w*volume,slider.h),0xB4E2AB,3.0);}
    hits.push(Hit{rect:Rect::new(slider.x,820.0,slider.w,30.0),action:Action::Volume(0.0),enabled:ready&&caps.volume});
}
pub fn snapshot(path:&str,profile:bool,fixture:bool,view:Option<&str>)->anyhow::Result<()>{
    let assets=Assets::load()?;let mut model=if fixture{Model::preview(profile)}else{let mut m=Model::default();if profile{m.mode=Mode::Profile}m};
    match view{
        Some("archive")=>model.mode=Mode::Archive,
        Some("wave")=>{model.mode=Mode::Archive;model.archive_view=ArchiveView::Wave;}
        Some("terminal")=>{model.mode=Mode::Archive;model.archive_view=ArchiveView::Terminal;}
        Some("tapes")=>model.mode=Mode::Tapes,
        Some("signal")=>model.mode=Mode::Signal,
        Some("history")=>model.mode=Mode::History,
        _=>{}
    }
    let mut surface=ImageSurface::create(Format::ARgb32,W as i32,H as i32)?;
    {let c=Context::new(&surface)?;render(&c,&assets,&model,W,H);c.status()?;}
    surface.flush();let stride=surface.stride()as usize;let mut rgba=vec![0u8;W as usize*H as usize*4];
    {let d=surface.data()?;for y in 0..H as usize{for x in 0..W as usize{let i=y*stride+x*4;let o=(y*W as usize+x)*4;rgba[o]=d[i+2];rgba[o+1]=d[i+1];rgba[o+2]=d[i];rgba[o+3]=255;}}}
    image::save_buffer_with_format(path,&rgba,W as u32,H as u32,image::ColorType::Rgba8,image::ImageFormat::Png)?;
    Ok(())
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    #[ignore = "Controlled offscreen render timing; run explicitly, not a hardware FPS test"]
    fn lumen_render_cpu_comparison(){
        use std::time::Instant;
        let a=Assets::load().unwrap();let mut m=Model::preview(false);
        let surface=ImageSurface::create(Format::ARgb32,W as i32,H as i32).unwrap();
        let c=Context::new(&surface).unwrap();let mut cache=SceneCache::default();
        for _ in 0..3{render(&c,&a,&m,W,H);render_cached(&mut cache,&c,&a,&m,W,H);}
        let (mut direct,mut cached)=(Vec::new(),Vec::new());
        // Alternating order, identical motion states, one surface; warm cache.
        for i in 0..48{
            m.advance(1.0/60.0);
            for use_cache in if i%2==0{[false,true]}else{[true,false]}{
                let start=Instant::now();
                if use_cache{render_cached(&mut cache,&c,&a,&m,W,H);}else{render(&c,&a,&m,W,H);}
                surface.flush();let elapsed=start.elapsed().as_secs_f64()*1000.0;
                if use_cache{cached.push(elapsed)}else{direct.push(elapsed)}
            }
        }
        direct.sort_by(f64::total_cmp);cached.sort_by(f64::total_cmp);
        println!("48 paired frames each; direct median {:.3} ms p95 {:.3}; cached median {:.3} ms p95 {:.3}; cached base rebuilds {}",direct[24],direct[45],cached[24],cached[45],cache.rebuilds);
        assert_eq!(cache.rebuilds,1);
    }
    #[test]fn deck_cache_reuses_static_base_and_matches_direct_render(){
        let a=Assets::load().unwrap();let mut m=Model::preview(false);
        let mut cache=SceneCache::default();
        let mut direct=ImageSurface::create(Format::ARgb32,W as i32,H as i32).unwrap();
        let mut cached=ImageSurface::create(Format::ARgb32,W as i32,H as i32).unwrap();
        {
            let c=Context::new(&cached).unwrap();
            render_cached(&mut cache,&c,&a,&m,W,H);assert_eq!(cache.rebuilds,1);
            m.advance(0.1);render_cached(&mut cache,&c,&a,&m,W,H);assert_eq!(cache.rebuilds,1);
            let d=Context::new(&direct).unwrap();render(&d,&a,&m,W,H);
        }
        direct.flush();cached.flush();
        let d=direct.data().unwrap();let p=cached.data().unwrap();
        let mut nonmatching=0usize;
        for (a,b) in d.chunks_exact(4).zip(p.chunks_exact(4)){
            if a.iter().zip(b).any(|(a,b)|a.abs_diff(*b)>2){nonmatching+=1;}
        }
        assert!(nonmatching<5,"{nonmatching} mismatched pixels");
        drop(d);drop(p);
        m.feedback="changed".into();
        let c=Context::new(&cached).unwrap();render_cached(&mut cache,&c,&a,&m,W,H);
        assert_eq!(cache.rebuilds,2);
        m.mode=Mode::Profile;render_cached(&mut cache,&c,&a,&m,W,H);assert!(cache.entry.is_none());
    }
    #[test]fn reference_archive_filter_is_case_insensitive_and_exact_scope(){
        let mut m=Model::default();m.archive_query="  VIOLET ".into();assert_eq!(m.archive_results(),vec![1]);
        m.archive_query="mixtape".into();assert_eq!(m.archive_results(),vec![6]);
        m.archive_query="not a record".into();assert!(m.archive_results().is_empty());
        m.archive_query.clear();assert_eq!(m.archive_results().len(),9);
    }
    #[test]fn album_switch_closes_before_swapping_and_reopens(){
        let mut m=Model::default();m.select_album(1);
        assert_eq!(m.selected,0);m.advance(0.1);assert_eq!(m.selected,0);
        m.select_album(2); // Latest selection wins while the case closes.
        for _ in 0..8{m.advance(0.1);}
        assert_eq!(m.selected,2);assert_eq!(m.open,0.0);assert!(m.target_open);
        for _ in 0..9{m.advance(0.1);}
        assert_eq!(m.open,1.0);assert!(!m.animation_active());
        m.select_album(3);m.motion=Motion::Reduced;m.advance(0.0);
        assert_eq!(m.selected,3);assert_eq!(m.open,1.0);
        m.select_album(99);assert_eq!(m.selected,3);
    }
    #[test]fn motion_is_reversible_and_idle_static(){
        let mut m=Model::default();assert!(!m.animation_active());
        m.target_open=false;m.advance(0.1);assert!(m.open<1.0&&m.open>0.0);
        let before=m.open;m.target_open=true;m.advance(0.05);assert!(m.open>before);
        m.motion=Motion::Reduced;m.advance(0.1);assert_eq!(m.open,1.0);assert!(!m.animation_active());
        let mut m=Model::preview(false);let angle=m.rotation;m.advance(0.1);assert!(m.rotation>angle);
        m.status.track.as_mut().unwrap().status="Paused".into();let angle=m.rotation;m.advance(0.1);
        assert_eq!(m.rotation,angle);assert!(!m.animation_active());
    }
}
