//! An optional, bounded image-only loader for the selected, confirmed browser
//! session. No provider API, browser cache, authentication, or media fetch.
use am_core::frontend::{FrontendSnapshot,SessionPhase,SourceConfidence};
use std::{io::{Cursor,Read},sync::{Arc,Mutex,Condvar},time::Duration};

const MAX_BYTES:usize=2*1024*1024;
const MAX_DIMENSION:u32=2048;
const THUMBNAIL:u32=384;

fn approved_url(raw:&str)->Option<String>{
    if raw.len()>2048{return None}
    let u=reqwest::Url::parse(raw).ok()?;
    let host=u.host_str()?;
    let path=u.path().to_ascii_lowercase();
    if u.scheme()!="https"||!u.username().is_empty()||u.password().is_some()||
        u.port().is_some()||u.query().is_some()||u.fragment().is_some()||
        !(host=="mzstatic.com"||host.ends_with(".mzstatic.com"))||
        !path.starts_with("/image/thumb/")||
        ![".jpg",".jpeg",".png",".webp"].iter().any(|x|path.ends_with(x)){
        return None
    }
    Some(u.to_string())
}
pub fn target(s:&FrontendSnapshot)->Option<String>{
    if s.phase!=SessionPhase::Ready||!s.can_control||s.source!=SourceConfidence::ApplePageReported||
        s.selected_player.is_none(){return None}
    approved_url(&s.track.as_ref()?.artwork_url)
}
fn decode(bytes:&[u8])->anyhow::Result<image::RgbImage>{
    anyhow::ensure!(!bytes.is_empty()&&bytes.len()<=MAX_BYTES,"Image byte bound");
    let mut reader=image::ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    anyhow::ensure!(matches!(reader.format(),Some(image::ImageFormat::Jpeg|image::ImageFormat::Png|image::ImageFormat::WebP)),"Unsupported image");
    let mut limits=image::Limits::default();
    limits.max_image_width=Some(MAX_DIMENSION);limits.max_image_height=Some(MAX_DIMENSION);
    limits.max_alloc=Some(32*1024*1024);
    reader.limits(limits);
    Ok(reader.decode()?.thumbnail(THUMBNAIL,THUMBNAIL).to_rgb8())
}
fn fetch(url:&str)->anyhow::Result<image::RgbImage>{
    let url=approved_url(url).ok_or_else(||anyhow::anyhow!("Unapproved artwork source"))?;
    // This client has no cookie store or auth headers, and never follows redirects.
    let client=reqwest::blocking::Client::builder().redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(2)).timeout(Duration::from_secs(4)).build()?;
    let response=client.get(url).header(reqwest::header::ACCEPT,"image/jpeg,image/png,image/webp").send()?;
    anyhow::ensure!(response.status().is_success(),"Image endpoint unavailable");
    let ty=response.headers().get(reqwest::header::CONTENT_TYPE).and_then(|v|v.to_str().ok()).unwrap_or("");
    anyhow::ensure!(matches!(ty.split(';').next().unwrap_or("").trim(),"image/jpeg"|"image/png"|"image/webp"),"Non-image response");
    anyhow::ensure!(response.content_length().map(|n|n<=MAX_BYTES as u64).unwrap_or(true),"Image body oversized");
    let mut bytes=Vec::new();response.take((MAX_BYTES+1)as u64).read_to_end(&mut bytes)?;
    decode(&bytes)
}
#[derive(Default)]
struct State{
    generation:u64,
    pending:Option<(u64,String)>,
    result:Option<(u64,image::RgbImage)>,
    stopped:bool,
}
type Mailbox=Arc<(Mutex<State>,Condvar)>;
fn run(mailbox:Mailbox){
    loop{
        let (generation,url)={
            let (lock,cv)=&*mailbox;
            let mut s=lock.lock().unwrap();
            while !s.stopped&&s.pending.is_none(){s=cv.wait(s).unwrap();}
            if s.stopped{return}
            s.pending.take().unwrap()
        };
        let result=fetch(&url).ok();
        let mut s=mailbox.0.lock().unwrap();
        if s.stopped{return}
        if s.generation==generation{s.result=result.map(|v|(generation,v));}
    }
}
#[derive(Default)]
pub struct ArtworkLoader{
    mailbox:Option<Mailbox>,
    target:Option<String>,
}
impl ArtworkLoader{
    /// Returns true when the visible image must be cleared. One latest pending
    /// job, one in-flight request, one result; no accumulating queue or retries.
    pub fn select(&mut self,next:Option<String>)->bool{
        if self.target==next{return false}
        if self.mailbox.is_none()&&next.is_some(){
            let mailbox=Arc::new((Mutex::new(State::default()),Condvar::new()));
            let worker=mailbox.clone();
            if std::thread::Builder::new().name("lumen-artwork".into()).spawn(move||run(worker)).is_err(){return true}
            self.mailbox=Some(mailbox);
        }
        self.target=next;
        if let Some(mailbox)=&self.mailbox{
            let mut s=mailbox.0.lock().unwrap();
            s.generation=s.generation.wrapping_add(1);
            s.result=None;
            s.pending=self.target.clone().map(|url|(s.generation,url));
            mailbox.1.notify_one();
        }
        true
    }
    pub fn take(&self)->Option<image::RgbImage>{
        let mut s=self.mailbox.as_ref()?.0.lock().unwrap();
        let current=s.generation;
        s.result.take().filter(|(generation,_)|*generation==current).map(|(_,img)|img)
    }
}
impl Drop for ArtworkLoader{
    fn drop(&mut self){if let Some(mailbox)=&self.mailbox{
        let mut s=mailbox.0.lock().unwrap();s.stopped=true;s.pending=None;s.result=None;mailbox.1.notify_one();
    }}
}

#[cfg(test)]
mod tests{
    use super::*;
    use serde_json::json;
    const SAFE:&str="https://is1-ssl.mzstatic.com/image/thumb/fixture/400x400bb.jpg";
    #[test]fn source_and_url_gate_fail_closed(){
        let mut status=FrontendSnapshot::from_browser_status(&json!({"selected":"browser","can_control":true,"source_confirmed":true,"track":{"status":"Playing","artwork_url":SAFE}}));
        assert_eq!(target(&status).as_deref(),Some(SAFE));
        status.source=SourceConfidence::BrowserSelectedUnverified;assert!(target(&status).is_none());
        status.source=SourceConfidence::ApplePageReported;status.phase=SessionPhase::Stale;assert!(target(&status).is_none());
        for bad in ["https://mzstatic.com.evil.test/image/thumb/a.jpg","https://mzstatic.com/image/thumb/a.jpg?secret=x","file:///tmp/private.jpg","https://user@mzstatic.com/image/thumb/a.jpg","https://mzstatic.com/media/a.jpg","http://mzstatic.com/image/thumb/a.jpg","https://mzstatic.com/image/thumb/a.mp3"]{
            assert!(approved_url(bad).is_none(),"{bad}");
        }
    }
    #[test]fn decode_small_and_reject_oversized_or_audio(){
        let mut bytes=Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(512,256,image::Rgb([13,88,21]))).write_to(&mut bytes,image::ImageFormat::Png).unwrap();
        let out=decode(bytes.get_ref()).unwrap();assert_eq!(out.dimensions(),(384,192));
        let mut oversized=Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(image::RgbImage::new(2049,1)).write_to(&mut oversized,image::ImageFormat::Png).unwrap();
        assert!(decode(oversized.get_ref()).is_err());
        assert!(decode(&vec![0;MAX_BYTES+1]).is_err());assert!(decode(b"ID3 synthetic not an image").is_err());
    }
    #[test]fn stale_result_not_exposed_no_network(){
        let mailbox=Arc::new((Mutex::new(State::default()),Condvar::new()));
        let mut loader=ArtworkLoader{mailbox:Some(mailbox.clone()),target:Some(SAFE.into())};
        {let mut s=mailbox.0.lock().unwrap();s.generation=2;s.result=Some((1,image::RgbImage::new(1,1)));}
        assert!(loader.take().is_none());
        {let mut s=mailbox.0.lock().unwrap();s.result=Some((2,image::RgbImage::new(1,1)));}
        assert!(loader.take().is_some());
        assert!(loader.select(None));assert!(loader.take().is_none());
    }
}
