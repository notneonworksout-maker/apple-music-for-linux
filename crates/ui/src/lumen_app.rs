//! Lumen native instrument shell. The backend owns real media state, the visual
//! canvas never fabricates a successful playback or account login.
use crate::lumen_visual::{self,Action,Assets,Hit,Mode,Model,Motion,W,H};
use crate::rpc_client::rpc_call;
use am_core::frontend::{FrontendSnapshot,APPLE_MUSIC_WEB_URL,FRONTEND_POLL_INTERVAL_MS};
use gtk4::{gdk,gio,glib,DrawingArea,EventControllerKey,EventControllerMotion,GestureClick};
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::AdwApplicationWindowExt;
use serde_json::{json,Value};
use std::cell::{Cell,RefCell};
use std::rc::Rc;
use std::sync::mpsc::{self,SyncSender,RecvTimeoutError};
use std::time::Duration;

enum Request{Discover,Select(String),Clear,Control(&'static str,Value)}
enum Update{Status(FrontendSnapshot),Browsers(Vec<String>),Feedback(String)}

fn worker(rx:mpsc::Receiver<Request>,tx:SyncSender<Update>){
    loop{
        match rx.recv_timeout(Duration::from_millis(FRONTEND_POLL_INTERVAL_MS as u64)){
            Ok(Request::Discover)=>{
                match rpc_call("browser.list",json!({})){
                    Ok(result)=>{
                        let names=result["browsers"].as_array().into_iter().flatten()
                            .filter_map(|v|v.as_str().map(str::to_owned)).collect();
                        if tx.send(Update::Browsers(names)).is_err(){return}
                    }
                    Err(e)=>if tx.send(Update::Feedback(e.to_string())).is_err(){return}
                }
            }
            Ok(request)=>{
                let result=match request{
                    Request::Select(name)=>rpc_call("browser.select",json!({"name":name,"confirmed":true})),
                    Request::Clear=>rpc_call("browser.clear",json!({})),
                    Request::Control(method,params)=>rpc_call(method,params),
                    Request::Discover=>unreachable!(),
                };
                let message=match result{Ok(_)=>"Request accepted; awaiting reported state.".into(),Err(e)=>e.to_string()};
                if tx.send(Update::Feedback(message)).is_err(){return}
            }
            Err(RecvTimeoutError::Timeout)=>{},
            Err(RecvTimeoutError::Disconnected)=>return,
        }
        let status=rpc_call("lumen.status",json!({})).and_then(|v|Ok(serde_json::from_value::<FrontendSnapshot>(v)?))
            .unwrap_or_else(|e|FrontendSnapshot::from_browser_status(&json!({"error":e.to_string()})));
        if tx.send(Update::Status(status)).is_err(){return}
    }
}

#[derive(serde::Serialize,serde::Deserialize)]
#[serde(default)]
struct LumenPrefs{local_profile:String,motion:Motion}
impl Default for LumenPrefs{
    fn default()->Self{Self{local_profile:"Lumen listener".into(),motion:Motion::Full}}
}
fn prefs_path()->std::path::PathBuf{am_core::config::AppConfig::config_dir().join("lumen-ui-v1.json")}
fn load_prefs(model:&mut Model){
    use std::io::Read;
    let mut raw=String::new();
    if std::fs::File::open(prefs_path()).and_then(|f|f.take(16_385).read_to_string(&mut raw)).is_ok()&&raw.len()<=16_384{
        if let Ok(prefs)=serde_json::from_str::<LumenPrefs>(&raw){
            model.local_profile=prefs.local_profile.chars().take(40).collect();
            model.motion=prefs.motion;
        }
    }
}
fn save_prefs(model:&Model)->anyhow::Result<()>{
    let path=prefs_path();
    std::fs::create_dir_all(path.parent().ok_or_else(||anyhow::anyhow!("Missing preference directory"))?)?;
    let data=serde_json::to_vec_pretty(&LumenPrefs{local_profile:model.local_profile.clone(),motion:model.motion})?;
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let tmp=path.with_extension(format!("json.{}.tmp",std::process::id()));
    let mut file=std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)?;
    let result=(|| -> std::io::Result<()> {file.write_all(&data)?;file.sync_all()?;std::fs::rename(&tmp,&path)})();
    if result.is_err(){let _=std::fs::remove_file(&tmp);}
    result?;Ok(())
}

fn edit_profile(area:&DrawingArea,model:Rc<RefCell<Model>>){
    let Some(parent)=area.root().and_downcast::<gtk4::Window>() else{return};
    let dialog=gtk4::Dialog::builder().title("Lumen local profile").transient_for(&parent).modal(true).build();
    dialog.add_button("Cancel",gtk4::ResponseType::Cancel);
    dialog.add_button("Save",gtk4::ResponseType::Accept);
    let body=dialog.content_area();
    body.set_spacing(10);body.set_margin_start(16);body.set_margin_end(16);body.set_margin_top(12);body.set_margin_bottom(12);
    let label=gtk4::Label::new(Some("Local display name only — not your Apple Account identity."));
    label.set_wrap(true);body.append(&label);
    let entry=gtk4::Entry::new();entry.set_max_length(40);entry.set_text(&model.borrow().local_profile);body.append(&entry);
    let area=area.clone();
    dialog.connect_response(move|dialog,response|{
        if response==gtk4::ResponseType::Accept{
            let name=entry.text().trim().to_string();
            if !name.is_empty(){
                let mut m=model.borrow_mut();m.local_profile=name;
                m.feedback=match save_prefs(&m){Ok(())=>"Local profile saved.".into(),Err(e)=>format!("Could not save profile: {e}")};
                area.queue_draw();
            }
        }
        dialog.close();
    });
    dialog.present();
}

fn queue(tx:&SyncSender<Request>,request:Request,model:&mut Model){
    if tx.try_send(request).is_err(){model.feedback="Control queue busy; retry explicitly.".into();}
}
fn request_action(a:&Action,x:f64,_y:f64,model:&mut Model,tx:&SyncSender<Request>){
    match a {
        Action::Mode(mode)=>model.mode=*mode,
        Action::OpenCase=>model.toggle_case(),
        Action::Motion=>{model.motion=match model.motion{Motion::Full=>Motion::Economy,Motion::Economy=>Motion::Reduced,Motion::Reduced=>Motion::Full};if model.motion==Motion::Reduced{model.advance(0.0);}
            if let Err(e)=save_prefs(model){model.feedback=format!("Could not save motion preference: {e}");}},
        Action::Album(index)=>{model.select_album(*index);
            model.feedback="Visual reference selected; browsing does not start playback.".into();},
        Action::Login=>{
            model.mode=Mode::Profile;
            match gio::AppInfo::launch_default_for_uri(APPLE_MUSIC_WEB_URL,None::<&gio::AppLaunchContext>){
                Ok(())=>model.feedback="Sign in on Apple Music’s official website, choose music, then find the active browser session.".into(),
                Err(e)=>model.feedback=format!("Could not open the browser: {e}"),
            }
        }
        Action::Discover=>queue(tx,Request::Discover,model),
        Action::SelectBrowser(name)=>{
            if model.browsers.contains(name){
                model.browser_choice=Some(name.clone());model.feedback="Confirm this is the active Apple Music session before attaching.".into();
            }else{
                model.browser_choice=None;model.feedback="Browser list changed; choose the active session again.".into();
            }
        }
        Action::Confirm=>if let Some(name)=model.browser_choice.clone().filter(|name|model.browsers.contains(name)){
            queue(tx,Request::Select(name),model);
        },
        Action::Disconnect=>queue(tx,Request::Clear,model),
        Action::Toggle=>if model.ready()&&model.status.capabilities.toggle{queue(tx,Request::Control("playback.toggle",json!({})),model)},
        Action::Previous=>if model.ready()&&model.status.capabilities.previous{queue(tx,Request::Control("playback.previous",json!({})),model)},
        Action::Next=>if model.ready()&&model.status.capabilities.next{queue(tx,Request::Control("playback.next",json!({})),model)},
        Action::Seek(_)=>if model.ready()&&model.status.capabilities.seek{
            let duration=model.status.track.as_ref().map(|t|t.duration_secs).unwrap_or(0.0);
            if duration>0.0{queue(tx,Request::Control("playback.seek",json!({"position_secs":duration*((x-489.0)/390.0).clamp(0.0,1.0)})),model)}
        },
        Action::Volume(_)=>if model.ready()&&model.status.capabilities.volume{
            queue(tx,Request::Control("playback.set_volume",json!({"volume":((x-1292.0)/101.0).clamp(0.0,1.0)})),model)
        },
        Action::EditProfile=>{},
    }
}

fn coordinates(area:&DrawingArea,x:f64,y:f64)->(f64,f64){
    let w=area.allocated_width()as f64;let h=area.allocated_height()as f64;
    let k=(w/W).min(h/H).max(0.000001);((x-(w-W*k)/2.0)/k,(y-(h-H*k)/2.0)/k)
}

fn ensure_ticks(area:&DrawingArea,model:Rc<RefCell<Model>>,running:Rc<Cell<bool>>){
    if !model.borrow().animation_active()||running.replace(true){return}
    let last=Cell::new(0i64);
    area.add_tick_callback(move|widget,clock|{
        if !widget.is_mapped(){running.set(false);return glib::ControlFlow::Break}
        let now=clock.frame_time();
        if last.get()==0 {last.set(now);return glib::ControlFlow::Continue}
        let dt=(now.saturating_sub(last.get())as f64)/1_000_000.0;
        if model.borrow().motion==Motion::Economy&&dt<1.0/30.0{return glib::ControlFlow::Continue}
        last.set(now);
        model.borrow_mut().advance(dt);
        widget.queue_draw();
        if model.borrow().animation_active(){glib::ControlFlow::Continue}
        else{running.set(false);glib::ControlFlow::Break}
    });
}

pub(crate) fn build(app:&adw::Application){
    let window=adw::ApplicationWindow::builder().application(app).title("Lumen Music")
        .default_width(1440).default_height(900).build();
    window.set_size_request(900,562);
    let assets=match Assets::load(){
        Ok(a)=>Rc::new(a),
        Err(e)=>{window.set_content(Some(&gtk4::Label::new(Some(&format!("Unable to load Lumen artwork: {e}")))));window.present();return;}
    };
    let area=DrawingArea::new();area.set_hexpand(true);area.set_vexpand(true);area.set_focusable(true);
    area.set_tooltip_text(Some("Lumen Music instrument. Space play/pause, O open case, Left/Right previous/next, P profile, L sign in. The stock browser controller remains available for standard widget accessibility."));
    let mut initial=Model::default();load_prefs(&mut initial);
    let model=Rc::new(RefCell::new(initial));
    let hits:Rc<RefCell<Vec<Hit>>>=Rc::new(RefCell::new(Vec::new()));
    let running=Rc::new(Cell::new(false));
    {
        let model=model.clone();let hits=hits.clone();let assets=assets.clone();
        let cache=RefCell::new(lumen_visual::SceneCache::default());
        area.set_draw_func(move|_,cr,w,h|{*hits.borrow_mut()=lumen_visual::render_cached(&mut cache.borrow_mut(),cr,&assets,&model.borrow(),w as f64,h as f64);});
    }
    let (tx,rx)=mpsc::sync_channel(8);let (updates,out)=mpsc::sync_channel(8);
    std::thread::spawn(move||worker(rx,updates));
    let click=GestureClick::new();
    {
        let area=area.clone();let model=model.clone();let hits=hits.clone();let tx=tx.clone();let running=running.clone();
        click.connect_pressed(move|_,_,x,y|{
            area.grab_focus();
            let (x,y)=coordinates(&area,x,y);
            let action=hits.borrow().iter().rev().find(|hit|hit.rect.contains(x,y)).map(|hit|(hit.action.clone(),hit.enabled));
            if let Some((action,enabled))=action{
                if enabled&&action==Action::EditProfile{edit_profile(&area,model.clone());}
                else if enabled{request_action(&action,x,y,&mut model.borrow_mut(),&tx);}
                else{model.borrow_mut().feedback="Control unavailable for the currently reported media session.".into();}
                area.queue_draw();ensure_ticks(&area,model.clone(),running.clone());
            }
        });
    }
    area.add_controller(click);
    let motion=EventControllerMotion::new();
    {
        let area=area.clone();let model=model.clone();let running=running.clone();
        motion.connect_motion(move|_,x,y|{
            let (x,y)=coordinates(&area,x,y);
            let active=x>95.0&&x<835.0&&y>230.0&&y<527.0;
            {let mut m=model.borrow_mut();if m.mode!=Mode::Deck||m.motion==Motion::Reduced{return}
                m.tilt_target=if active{((x-440.0)/350.0).clamp(-1.0,1.0)}else{0.0};}
            ensure_ticks(&area,model.clone(),running.clone());
        });
    }
    {
        let area=area.clone();let model=model.clone();let running=running.clone();
        motion.connect_leave(move|_|{model.borrow_mut().tilt_target=0.0;ensure_ticks(&area,model.clone(),running.clone());});
    }
    area.add_controller(motion);
    let key=EventControllerKey::new();
    {
        let area=area.clone();let model=model.clone();let running=running.clone();let tx=tx.clone();
        key.connect_key_pressed(move|_,key,_,_|{
            let action=match key{
                gdk::Key::space=>Action::Toggle,
                gdk::Key::o|gdk::Key::O=>Action::OpenCase,
                gdk::Key::Left=>Action::Previous,
                gdk::Key::Right=>Action::Next,
                gdk::Key::p|gdk::Key::P=>Action::Mode(Mode::Profile),
                gdk::Key::l|gdk::Key::L=>Action::Login,
                gdk::Key::Escape=>Action::Mode(Mode::Deck),
                _=>return glib::Propagation::Proceed,
            };
            request_action(&action,0.0,0.0,&mut model.borrow_mut(),&tx);
            area.queue_draw();ensure_ticks(&area,model.clone(),running.clone());glib::Propagation::Stop
        });
    }
    area.add_controller(key);
    {
        let weak=window.downgrade();let area=area.clone();let model=model.clone();let running=running.clone();let assets=assets.clone();
        let mut artwork=crate::lumen_artwork::ArtworkLoader::default();
        glib::timeout_add_local(Duration::from_millis(250),move||{
            if weak.upgrade().map(|w|!w.is_visible()).unwrap_or(true){return glib::ControlFlow::Break}
            let mut changed=false;
            for _ in 0..8{match out.try_recv(){
                Ok(Update::Status(status))=>{let mut m=model.borrow_mut();if m.status!=status{m.status=status;changed=true;}}
                Ok(Update::Browsers(browsers))=>{let mut m=model.borrow_mut();m.browsers=browsers;m.browser_choice=None;changed=true;}
                Ok(Update::Feedback(feedback))=>{model.borrow_mut().feedback=feedback;changed=true;}
                Err(mpsc::TryRecvError::Empty)=>break,
                Err(mpsc::TryRecvError::Disconnected)=>return glib::ControlFlow::Break,
            }}
            if artwork.select(crate::lumen_artwork::target(&model.borrow().status)){
                assets.replace_live_art(None);changed=true;
            }
            if let Some(img)=artwork.take(){assets.replace_live_art(Some(img));changed=true;}
            if changed{area.queue_draw();ensure_ticks(&area,model.clone(),running.clone());}
            glib::ControlFlow::Continue
        });
    }
    window.set_content(Some(&area));window.present();area.grab_focus();
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn stale_browser_hit_does_not_select_replacement(){
        let mut m=Model::default();
        let (tx,rx)=mpsc::sync_channel(8);
        m.browsers=vec!["new".into()];
        request_action(&Action::SelectBrowser("old".into()),0.0,0.0,&mut m,&tx);
        request_action(&Action::Confirm,0.0,0.0,&mut m,&tx);
        assert!(m.browser_choice.is_none()&&rx.try_recv().is_err());
        request_action(&Action::SelectBrowser("new".into()),0.0,0.0,&mut m,&tx);
        assert!(rx.try_recv().is_err()); // selection alone never dispatches
        request_action(&Action::Confirm,0.0,0.0,&mut m,&tx);
        assert!(matches!(rx.try_recv(),Ok(Request::Select(name)) if name=="new"));
    }
    #[test]fn transport_is_fail_closed_until_ready_and_capable(){
        let mut m=Model::default();let (tx,rx)=mpsc::sync_channel(8);
        for action in [Action::Toggle,Action::Previous,Action::Next,Action::Seek(0.0),Action::Volume(0.0)]{
            request_action(&action,600.0,0.0,&mut m,&tx);
        }
        assert!(rx.try_recv().is_err());
        m=Model::preview(false);m.status.capabilities.next=false;
        request_action(&Action::Next,0.0,0.0,&mut m,&tx);assert!(rx.try_recv().is_err());
        request_action(&Action::Toggle,0.0,0.0,&mut m,&tx);
        assert!(matches!(rx.try_recv(),Ok(Request::Control("playback.toggle",_))));
    }
}
