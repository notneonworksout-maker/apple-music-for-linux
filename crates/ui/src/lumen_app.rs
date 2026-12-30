//! Lumen native instrument shell. The backend owns real media state, the visual
//! canvas never fabricates a successful playback or account login.
use crate::lumen_visual::{self,Action,ArchiveView,Assets,Hit,LocalObservation,Mode,Model,Motion,W,H};
use crate::rpc_client::rpc_call_with_timeout;
use am_core::frontend::{FrontendSnapshot,APPLE_MUSIC_WEB_URL,FRONTEND_POLL_INTERVAL_MS};
use gtk4::{gdk,gio,glib,DrawingArea,EventControllerKey,EventControllerMotion,GestureClick};
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::AdwApplicationWindowExt;
use serde_json::{json,Value};
use std::cell::{Cell,RefCell};
use std::rc::Rc;
use std::sync::mpsc::{self,SyncSender,RecvTimeoutError};
use std::time::{Duration,Instant};

enum Request{Discover,History,Select(String),Clear(String),Control(String,&'static str,Value)}
struct TimedRequest{request:Request,enqueued:Instant}
const INTENT_TTL:Duration=Duration::from_millis(750);
impl TimedRequest{
    fn fresh_at(&self,now:Instant)->bool{now.saturating_duration_since(self.enqueued)<INTENT_TTL}
}
fn rpc_call(method:&str,params:Value)->anyhow::Result<Value>{
    rpc_call_with_timeout(method,params,Duration::from_secs(6),Duration::from_secs(1))
}
enum Update{Status(FrontendSnapshot),Browsers(Vec<String>),History(Result<Vec<LocalObservation>,String>),Feedback(String)}

fn status_update(tx:&SyncSender<Update>)->bool{
    let mut status=rpc_call("lumen.status",json!({})).and_then(|v|Ok(serde_json::from_value::<FrontendSnapshot>(v)?))
        .unwrap_or_else(|e|FrontendSnapshot::from_browser_status(&json!({"error":e.to_string()})));
    if status.phase==am_core::frontend::SessionPhase::Ready&&status.selection_id.is_none(){
        status=FrontendSnapshot::from_browser_status(&json!({"error":"This Lumen controller requires a daemon with guarded media controls; update/restart it."}));
    }
    tx.send(Update::Status(status)).is_ok()
}
fn worker(rx:mpsc::Receiver<TimedRequest>,tx:SyncSender<Update>){
    if !status_update(&tx){return}
    loop{
        match rx.recv_timeout(Duration::from_millis(FRONTEND_POLL_INTERVAL_MS as u64)){
            Ok(item) if !item.fresh_at(Instant::now())=>{
                if matches!(item.request,Request::History){
                    if tx.send(Update::History(Err("History request expired; refresh explicitly.".into()))).is_err(){return}
                }else if tx.send(Update::Feedback("Control expired before dispatch; retry explicitly.".into())).is_err(){return}
            }
            Ok(TimedRequest{request:Request::Discover,..})=>{
                match rpc_call("browser.list",json!({})){
                    Ok(result)=>{
                        let names=result["browsers"].as_array().into_iter().flatten()
                            .filter_map(|v|v.as_str().map(str::to_owned)).collect();
                        if tx.send(Update::Browsers(names)).is_err(){return}
                    }
                    Err(e)=>if tx.send(Update::Feedback(e.to_string())).is_err(){return}
                }
            }
            Ok(TimedRequest{request:Request::History,..})=>{
                let result=rpc_call("lumen.history",json!({"limit":10})).and_then(|v|Ok(serde_json::from_value::<Vec<LocalObservation>>(v["observations"].clone())?)).map_err(|e|e.to_string());
                if tx.send(Update::History(result)).is_err(){return}
            }
            Ok(TimedRequest{request,..})=>{
                let result=match request{
                    Request::Select(name)=>rpc_call("browser.select",json!({"name":name,"confirmed":true})),
                    Request::Clear(selection_id)=>rpc_call("lumen.clear",json!({"selection_id":selection_id})),
                    Request::Control(selection_id,method,params)=>rpc_call("lumen.control",json!({"selection_id":selection_id,"method":method,"params":params})),
                    Request::Discover|Request::History=>unreachable!(),
                };
                let message=match result{Ok(_)=>"Request accepted; awaiting reported state.".into(),Err(e)=>e.to_string()};
                if tx.send(Update::Feedback(message)).is_err(){return}
            }
            Err(RecvTimeoutError::Timeout)=>{},
            Err(RecvTimeoutError::Disconnected)=>return,
        }
        if !status_update(&tx){return}
    }
}

#[derive(serde::Serialize,serde::Deserialize)]
#[serde(default)]
struct LumenPrefs{local_profile:String,motion:Motion,archive_view:ArchiveView,tape_label:String,tape_side:String}
impl Default for LumenPrefs{
    fn default()->Self{Self{local_profile:"Lumen listener".into(),motion:Motion::Economy,archive_view:ArchiveView::Shelf,tape_label:"Nocturne FM".into(),tape_side:"A · STEREO".into()}}
}
fn prefs_path()->std::path::PathBuf{am_core::config::AppConfig::config_dir().join("lumen-ui-v1.json")}
fn load_prefs(model:&mut Model){
    use std::io::Read;
    let mut raw=String::new();
    if std::fs::File::open(prefs_path()).and_then(|f|f.take(16_385).read_to_string(&mut raw)).is_ok()&&raw.len()<=16_384{
        if let Ok(prefs)=serde_json::from_str::<LumenPrefs>(&raw){
            model.local_profile=prefs.local_profile.chars().filter(|c|!c.is_control()).take(40).collect();
            model.motion=prefs.motion;model.archive_view=prefs.archive_view;
            model.tape_label=prefs.tape_label.chars().filter(|c|!c.is_control()).take(52).collect();model.tape_side=prefs.tape_side.chars().filter(|c|!c.is_control()).take(40).collect();
        }
    }
}
fn save_prefs(model:&Model)->anyhow::Result<()>{
    let path=prefs_path();
    std::fs::create_dir_all(path.parent().ok_or_else(||anyhow::anyhow!("Missing preference directory"))?)?;
    let data=serde_json::to_vec_pretty(&LumenPrefs{local_profile:model.local_profile.clone(),motion:model.motion,archive_view:model.archive_view,tape_label:model.tape_label.clone(),tape_side:model.tape_side.clone()})?;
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

fn edit_archive_or_tape(area:&DrawingArea,model:Rc<RefCell<Model>>,tape:bool){
    let Some(parent)=area.root().and_downcast::<gtk4::Window>()else{return};
    let dialog=gtk4::Dialog::builder().title(if tape{"Local cassette label"}else{"Search reference archive"}).transient_for(&parent).modal(true).build();
    dialog.add_button("Cancel",gtk4::ResponseType::Cancel);dialog.add_button(if tape{"Save"}else{"Search"},gtk4::ResponseType::Accept);
    let body=dialog.content_area();body.set_spacing(10);body.set_margin_start(16);body.set_margin_end(16);body.set_margin_top(12);body.set_margin_bottom(12);
    let label=gtk4::Label::new(Some(if tape{"These labels are saved on this device only."}else{"Search the fictional reference collection by title, artist or media type. Apple Music catalog search stays in the official browser."}));
    label.set_wrap(true);body.append(&label);
    let first=gtk4::Entry::new();first.set_max_length(if tape{52}else{128});
    let initial=if tape{model.borrow().tape_label.clone()}else{model.borrow().archive_query.clone()};
    first.set_text(&initial);body.append(&first);
    let second=gtk4::Entry::new();second.set_max_length(40);
    if tape{second.set_text(&model.borrow().tape_side);body.append(&second);}
    let area=area.clone();let focus_entry=first.clone();
    dialog.connect_response(move|dialog,response|{
        if response==gtk4::ResponseType::Accept{
            let mut m=model.borrow_mut();
            if tape{
                let title=first.text().trim().to_string();
                if !title.is_empty(){m.tape_label=title;m.tape_side=second.text().trim().to_string();
                    m.feedback=match save_prefs(&m){Ok(())=>"Local cassette label saved.".into(),Err(e)=>format!("Could not save label: {e}")};
                }
            }else{
                m.archive_query=first.text().trim().to_string();m.mode=Mode::Archive;m.feedback="Reference archive filtered.".into();
            }
            area.queue_draw();
        }
        dialog.close();
    });
    dialog.present();focus_entry.grab_focus();
}

fn volume_from_dial(x:f64,y:f64)->Option<f64>{
    let dx=x-1121.0;let dy=y-835.0;
    if dx.hypot(dy)<3.0{return None}
    let tau=std::f64::consts::TAU;let arc=std::f64::consts::PI*1.5;
    let relative=(dy.atan2(dx)-std::f64::consts::PI*0.75).rem_euclid(tau);
    Some(if relative<=arc{relative/arc}else if relative-arc<(tau-relative){1.0}else{0.0})
}
fn focus_next(hits:&[Hit],current:Option<&Action>,back:bool)->Option<Action>{
    let mut actions=Vec::<Action>::new();
    for h in hits.iter().filter(|h|h.enabled){if !actions.contains(&h.action){actions.push(h.action.clone());}}
    if actions.is_empty(){return None}
    let i=current.and_then(|a|actions.iter().position(|v|v==a));
    Some(actions[match (i,back){(None,false)=>0,(None,true)=>actions.len()-1,(Some(i),false)=>(i+1)%actions.len(),(Some(i),true)=>(i+actions.len()-1)%actions.len()}].clone())
}
fn queue(tx:&SyncSender<TimedRequest>,request:Request,model:&mut Model){
    let history=matches!(request,Request::History);
    if tx.try_send(TimedRequest{request,enqueued:Instant::now()}).is_err(){
        model.feedback="Control queue busy; retry explicitly.".into();
        if history{model.history_message="History request busy; refresh explicitly.".into();}
    }else{model.feedback="Request queued; not yet confirmed.".into();}
}
fn control(tx:&SyncSender<TimedRequest>,method:&'static str,params:Value,model:&mut Model){
    if let Some(id)=model.status.selection_id.clone(){queue(tx,Request::Control(id,method,params),model);}
}
fn request_action(a:&Action,x:f64,y:f64,model:&mut Model,tx:&SyncSender<TimedRequest>){
    match a {
        Action::Mode(mode)=>{model.mode=*mode;if *mode==Mode::History{model.history_message="Loading local observations...".into();queue(tx,Request::History,model);}},
        Action::RefreshHistory=>{model.history_message="Loading local observations...".into();queue(tx,Request::History,model);},
        Action::OpenCase=>model.toggle_case(),
        Action::Motion=>{model.motion=match model.motion{Motion::Full=>Motion::High,Motion::High=>Motion::Economy,Motion::Economy=>Motion::Reduced,Motion::Reduced=>Motion::Full};if model.motion==Motion::Reduced{model.advance(0.0);}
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
        Action::Disconnect=>if let Some(id)=model.status.selection_id.clone(){queue(tx,Request::Clear(id),model)},
        Action::Toggle=>if model.ready()&&model.status.capabilities.toggle{control(tx,"playback.toggle",json!({}),model)},
        Action::Previous=>if model.ready()&&model.status.capabilities.previous{control(tx,"playback.previous",json!({}),model)},
        Action::Next=>if model.ready()&&model.status.capabilities.next{control(tx,"playback.next",json!({}),model)},
        Action::Seek(_)=>if model.ready()&&model.status.capabilities.seek{
            if let Some(track)=model.status.track.as_ref().filter(|t|t.duration_secs>0.0&&!t.id.is_empty()){
                control(tx,"playback.seek",json!({"position_secs":track.duration_secs*((x-489.0)/390.0).clamp(0.0,1.0),"expected_track_id":track.id}),model);
            }
        },
        Action::Volume(_)=>if model.ready()&&model.status.capabilities.volume{
            control(tx,"playback.set_volume",json!({"volume":((x-1292.0)/101.0).clamp(0.0,1.0)}),model)
        },
        Action::ArchiveView(view)=>{model.archive_view=*view;model.mode=Mode::Archive;
            if let Err(e)=save_prefs(model){model.feedback=format!("Could not save archive view: {e}");}},
        Action::ClearSearch=>{model.archive_query.clear();model.feedback="Reference archive reset.".into();},
        Action::VolumeDial=>if model.ready()&&model.status.capabilities.volume{
            if let Some(volume)=volume_from_dial(x,y){control(tx,"playback.set_volume",json!({"volume":volume}),model);}
        },
        Action::EditProfile|Action::EditTape|Action::SearchArchive=>{},
    }
}

fn coordinates(area:&DrawingArea,x:f64,y:f64)->(f64,f64){
    let w=area.allocated_width()as f64;let h=area.allocated_height()as f64;
    let k=(w/W).min(h/H).max(0.000001);((x-(w-W*k)/2.0)/k,(y-(h-H*k)/2.0)/k)
}

fn minimized(area:&DrawingArea)->bool{
    area.native().and_then(|n|n.surface()).and_downcast::<gdk::Toplevel>()
        .map(|s|s.state().contains(gdk::ToplevelState::MINIMIZED)).unwrap_or(false)
}
fn ensure_ticks(area:&DrawingArea,model:Rc<RefCell<Model>>,running:Rc<Cell<bool>>){
    if !area.is_mapped()||minimized(area)||!model.borrow().animation_active()||running.replace(true){return}
    let last=Cell::new(0i64);let next_due=Cell::new(0i64);let old_motion=Cell::new(Motion::Reduced);
    area.add_tick_callback(move|widget,clock|{
        if !widget.is_mapped()||minimized(widget){running.set(false);return glib::ControlFlow::Break}
        let now=clock.frame_time();
        let motion=model.borrow().motion;
        if motion==Motion::Reduced{running.set(false);return glib::ControlFlow::Break}
        let interval=(motion.interval()*1_000_000.0).round()as i64;
        if last.get()==0 || old_motion.get()!=motion{
            last.set(now);next_due.set(now.saturating_add(interval));old_motion.set(motion);return glib::ControlFlow::Continue
        }
        if now<next_due.get(){return glib::ControlFlow::Continue}
        let dt=(now.saturating_sub(last.get())as f64)/1_000_000.0;
        let due=next_due.get();let missed=now.saturating_sub(due)/interval;
        next_due.set(due.saturating_add((missed+1).saturating_mul(interval)));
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
    let focus=Rc::new(RefCell::new(None::<Action>));
    let running=Rc::new(Cell::new(false));
    {
        let model=model.clone();let hits=hits.clone();let assets=assets.clone();let focus=focus.clone();
        let cache=RefCell::new(lumen_visual::SceneCache::default());
        area.set_draw_func(move|_,cr,w,h|{
            *hits.borrow_mut()=lumen_visual::render_cached(&mut cache.borrow_mut(),cr,&assets,&model.borrow(),w as f64,h as f64);
            if let Some(action)=focus.borrow().as_ref(){if let Some(hit)=hits.borrow().iter().find(|h|h.enabled&&&h.action==action){
                lumen_visual::draw_focus(cr,hit.rect,w as f64,h as f64);
            }}
        });
    }
    let (tx,rx)=mpsc::sync_channel(1);let (updates,out)=mpsc::sync_channel(8);
    std::thread::spawn(move||worker(rx,updates));
    let click=GestureClick::new();
    {
        let area=area.clone();let model=model.clone();let hits=hits.clone();let tx=tx.clone();let running=running.clone();let focus=focus.clone();
        click.connect_pressed(move|_,_,x,y|{
            area.grab_focus();
            let (x,y)=coordinates(&area,x,y);
            let action=hits.borrow().iter().rev().find(|hit|hit.rect.contains(x,y)).map(|hit|(hit.action.clone(),hit.enabled));
            if let Some((action,enabled))=action{
                if enabled{*focus.borrow_mut()=Some(action.clone());}
                if enabled&&action==Action::EditProfile{edit_profile(&area,model.clone());}
                else if enabled&&action==Action::EditTape{edit_archive_or_tape(&area,model.clone(),true);}
                else if enabled&&action==Action::SearchArchive{edit_archive_or_tape(&area,model.clone(),false);}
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
        let area=area.clone();let model=model.clone();let running=running.clone();let tx=tx.clone();let focus=focus.clone();let hits=hits.clone();
        key.connect_key_pressed(move|_,key,_,modifiers|{
            if key==gdk::Key::Tab||key==gdk::Key::ISO_Left_Tab{
                let back=key==gdk::Key::ISO_Left_Tab||modifiers.contains(gdk::ModifierType::SHIFT_MASK);
                let next=focus_next(&hits.borrow(),focus.borrow().as_ref(),back);
                *focus.borrow_mut()=next;area.queue_draw();return glib::Propagation::Stop
            }
            if (key==gdk::Key::k||key==gdk::Key::K)&&modifiers.contains(gdk::ModifierType::CONTROL_MASK){
                edit_archive_or_tape(&area,model.clone(),false);return glib::Propagation::Stop
            }
            if key==gdk::Key::Left||key==gdk::Key::Right{
                let chosen=focus.borrow().clone().filter(|a|hits.borrow().iter().any(|h|h.enabled&&&h.action==a));
                let delta=if key==gdk::Key::Left{-1.0}else{1.0};
                let mut m=model.borrow_mut();
                if let Some(action)=chosen{
                    if m.ready()&&matches!(action,Action::Volume(_)|Action::VolumeDial)&&m.status.capabilities.volume{
                        if let Some(t)=m.status.track.as_ref(){let volume=(t.volume+delta*0.05).clamp(0.0,1.0);control(&tx,"playback.set_volume",json!({"volume":volume}),&mut m);}
                        area.queue_draw();return glib::Propagation::Stop
                    }
                    if m.ready()&&matches!(action,Action::Seek(_))&&m.status.capabilities.seek{
                        if let Some(t)=m.status.track.as_ref().filter(|t|!t.id.is_empty()&&t.duration_secs>0.0){
                            let params=json!({"position_secs":(t.position_secs+delta*5.0).clamp(0.0,t.duration_secs),"expected_track_id":t.id});
                            control(&tx,"playback.seek",params,&mut m);
                        }
                        area.queue_draw();return glib::Propagation::Stop
                    }
                }
            }
            if key==gdk::Key::Return||key==gdk::Key::KP_Enter{
                let chosen=focus.borrow().clone().filter(|a|hits.borrow().iter().any(|h|h.enabled&&&h.action==a));
                if let Some(action)=chosen{
                    match action{
                        Action::EditProfile=>edit_profile(&area,model.clone()),
                        Action::EditTape=>edit_archive_or_tape(&area,model.clone(),true),
                        Action::SearchArchive=>edit_archive_or_tape(&area,model.clone(),false),
                        Action::Volume(_)|Action::VolumeDial|Action::Seek(_)=>{model.borrow_mut().feedback="Use left/right arrows to adjust this control.".into();},
                        _=>request_action(&action,0.0,0.0,&mut model.borrow_mut(),&tx),
                    }
                    area.queue_draw();ensure_ticks(&area,model.clone(),running.clone());return glib::Propagation::Stop
                }
            }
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
            *focus.borrow_mut()=None;request_action(&action,0.0,0.0,&mut model.borrow_mut(),&tx);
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
                Ok(Update::History(result))=>{let mut m=model.borrow_mut();
                    match result{Ok(rows)=>{m.history=rows;m.history_message=format!("{} most recent local observations",m.history.len());},
                        Err(error)=>{m.history.clear();m.history_message=format!("History unavailable: {error}");}}
                    changed=true;
                }
                Ok(Update::Feedback(feedback))=>{model.borrow_mut().feedback=feedback;changed=true;}
                Err(mpsc::TryRecvError::Empty)=>break,
                Err(mpsc::TryRecvError::Disconnected)=>return glib::ControlFlow::Break,
            }}
            if artwork.select(crate::lumen_artwork::target(&model.borrow().status)){
                assets.replace_live_art(None);changed=true;
            }
            if let Some(img)=artwork.take(){assets.replace_live_art(Some(img));changed=true;}
            if changed&&!minimized(&area){area.queue_draw();}
            // Re-arm after restoring the window, without keeping a tick
            // callback spinning while it is minimized.
            ensure_ticks(&area,model.clone(),running.clone());
            glib::ControlFlow::Continue
        });
    }
    window.set_content(Some(&area));window.present();area.grab_focus();
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn rotary_dial_endpoints_and_keyboard_focus(){
        let p=|angle:f64|volume_from_dial(1121.0+20.0*angle.cos(),835.0+20.0*angle.sin()).unwrap();
        assert!(p(std::f64::consts::PI*0.75)<0.00001);
        assert!((p(std::f64::consts::PI*1.5)-0.5).abs()<0.00001);
        assert!(p(std::f64::consts::PI*2.25)>0.99999);
        assert!(volume_from_dial(1121.0,835.0).is_none());
        let r=lumen_visual::Rect::new(0.0,0.0,1.0,1.0);
        let hits=[Hit{rect:r,action:Action::OpenCase,enabled:true},Hit{rect:r,action:Action::OpenCase,enabled:true},
            Hit{rect:r,action:Action::Toggle,enabled:false},Hit{rect:r,action:Action::Mode(Mode::Profile),enabled:true}];
        assert_eq!(focus_next(&hits,None,false),Some(Action::OpenCase));
        assert_eq!(focus_next(&hits,Some(&Action::OpenCase),false),Some(Action::Mode(Mode::Profile)));
        assert_eq!(focus_next(&hits,Some(&Action::OpenCase),true),Some(Action::Mode(Mode::Profile)));
    }
    #[test]fn abandoned_control_expires_before_dispatch(){
        let start=Instant::now();let item=TimedRequest{request:Request::Discover,enqueued:start};
        assert!(item.fresh_at(start+Duration::from_millis(749)));
        assert!(!item.fresh_at(start+Duration::from_millis(750)));
    }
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
        assert!(matches!(rx.try_recv(),Ok(TimedRequest{request:Request::Select(name),..}) if name=="new"));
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
        assert!(matches!(rx.try_recv(),Ok(TimedRequest{request:Request::Control(_,"playback.toggle",_),..})));
    }
}
