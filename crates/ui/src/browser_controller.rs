//! Minimal functional GTK controller for the no-developer-account backend.
//! This is not a visual redesign. The browser owns sign-in, media and catalog.
use crate::rpc_client::rpc_call;
use gtk4::glib;
use gtk4::gio;
use gtk4::prelude::*;
use gtk4::{Box as GtkBox, Button, CheckButton, DropDown, StringList, StringObject, Label, Orientation, SpinButton};
use libadwaita as adw;
use libadwaita::prelude::AdwApplicationWindowExt;
use serde_json::{json, Value};
use std::sync::mpsc::{self, SyncSender, RecvTimeoutError};
use std::time::Duration;

enum Request {
    Discover,
    Select(String),
    Clear,
    Control(&'static str, Value),
}
enum Response {
    Browsers(Vec<String>),
    Status(Value),
    Feedback(String),
}

// Single bounded worker: no thread-per-click, no overlapping RPCs and no
// unbounded widget/event queue. Status refresh has no playback side effects.
fn worker(requests: mpsc::Receiver<Request>, updates: SyncSender<Response>) {
    loop {
        let result = requests.recv_timeout(Duration::from_secs(2));
        match result {
            Ok(Request::Discover) => {
                match rpc_call("browser.list",json!({})) {
                    Ok(v) => {
                        let names=v["browsers"].as_array().into_iter().flatten()
                            .filter_map(|v|v.as_str().map(str::to_owned)).collect();
                        if updates.send(Response::Browsers(names)).is_err() { return; }
                    }
                    Err(e) => if updates.send(Response::Feedback(e.to_string())).is_err() { return; },
                }
            }
            Ok(request) => {
                let result=match request {
                    Request::Select(name)=>rpc_call("browser.select",json!({"name":name,"confirmed":true})),
                    Request::Clear=>rpc_call("browser.clear",json!({})),
                    Request::Control(method,params)=>rpc_call(method,params),
                    Request::Discover=>unreachable!(),
                };
                if updates.send(Response::Feedback(match result {
                    Ok(_)=>"Request accepted by the selected backend.".into(),
                    Err(e)=>e.to_string(),
                })).is_err() { return; }
            }
            Err(RecvTimeoutError::Disconnected)=>return,
            Err(RecvTimeoutError::Timeout)=>{},
        }
        let current=rpc_call("browser.status",json!({})).unwrap_or_else(|e|json!({"error":e.to_string()}));
        if updates.send(Response::Status(current)).is_err() { return; }
    }
}

fn submit(tx:&SyncSender<Request>,request:Request,feedback:&Label) {
    if tx.try_send(request).is_err(){
        feedback.set_text("Controller busy or disconnected; please retry.");
    }
}

pub(crate) fn build(app:&adw::Application) {
    let win=adw::ApplicationWindow::builder().application(app).title("Apple Music — Browser control")
        .default_width(620).default_height(470).build();
    let content=GtkBox::new(Orientation::Vertical,12);
    content.set_margin_start(18);
    content.set_margin_end(18);
    content.set_margin_top(18);
    content.set_margin_bottom(18);
    let intro=Label::new(Some("Sign in and choose music in Apple's official web player. This controller only uses the selected browser's standard media controls."));
    intro.set_wrap(true);
    intro.set_xalign(0.0);
    content.append(&intro);
    let open=Button::with_label("Open Apple Music");
    content.append(&open);

    let selectors=GtkBox::new(Orientation::Horizontal,8);
    let browser_model=StringList::new(&[]);
    let browser_list=DropDown::new(Some(browser_model.clone()), None::<gtk4::Expression>);
    browser_list.set_hexpand(true);
    let refresh=Button::with_label("Find browser sessions");
    selectors.append(&browser_list);
    selectors.append(&refresh);
    content.append(&selectors);
    let confirm=CheckButton::with_label("I confirm this browser's active media session is Apple Music");
    content.append(&confirm);
    let select=Button::with_label("Select confirmed session");
    select.set_sensitive(false);
    let clear=Button::with_label("Disconnect controller");
    content.append(&select);
    content.append(&clear);
    let status=Label::new(Some("Waiting for backend status…"));
    status.set_wrap(true);
    status.set_xalign(0.0);
    content.append(&status);
    let title=Label::new(Some("No selected track"));
    title.set_wrap(true);
    title.set_xalign(0.0);
    content.append(&title);

    let transport=GtkBox::new(Orientation::Horizontal,8);
    let mut controls=Vec::new();
    for (label,method,capability) in [
        ("Previous","playback.previous","previous"),
        ("Play","playback.play","play"),
        ("Pause","playback.pause","pause"),
        ("Next","playback.next","next"),
    ]{
        let button=Button::with_label(label);
        button.set_sensitive(false);
        transport.append(&button);
        controls.push((button,method,capability));
    }
    content.append(&transport);
    let adjustment=GtkBox::new(Orientation::Horizontal,8);
    let position=SpinButton::with_range(0.0,1.0,1.0);
    let seek=Button::with_label("Seek (seconds)");
    seek.set_sensitive(false);
    let volume=SpinButton::with_range(0.0,100.0,1.0);
    volume.set_value(100.0);
    let set_volume=Button::with_label("Set volume (%)");
    set_volume.set_sensitive(false);
    adjustment.append(&position);
    adjustment.append(&seek);
    adjustment.append(&volume);
    adjustment.append(&set_volume);
    content.append(&adjustment);
    let progress=Label::new(None);
    progress.set_xalign(0.0);
    content.append(&progress);
    let feedback=Label::new(None);
    feedback.set_wrap(true);
    feedback.set_xalign(0.0);
    content.append(&feedback);
    win.set_content(Some(&content));

    let (tx,rx)=mpsc::sync_channel(8);
    let (updates,results)=mpsc::sync_channel(8);
    std::thread::spawn(move||worker(rx,updates));

    { let feedback=feedback.clone(); open.connect_clicked(move |_|{
        if let Err(e)=gio::AppInfo::launch_default_for_uri("https://music.apple.com/",None::<&gio::AppLaunchContext>){
            feedback.set_text(&format!("Unable to open browser: {e}"));
        }
    }); }
    { let tx=tx.clone();let feedback=feedback.clone();refresh.connect_clicked(move |_|submit(&tx,Request::Discover,&feedback)); }
    { let list=browser_list.clone();let select=select.clone();confirm.connect_toggled(move|c|select.set_sensitive(c.is_active()&&list.selected_item().is_some())); }
    { let confirm=confirm.clone();let select=select.clone();browser_list.connect_selected_notify(move |_|{confirm.set_active(false);select.set_sensitive(false);}); }
    { let tx=tx.clone();let feedback=feedback.clone();let list=browser_list.clone();let confirm=confirm.clone();
        select.connect_clicked(move |_|{
            if confirm.is_active(){if let Some(name)=list.selected_item().and_downcast::<StringObject>(){submit(&tx,Request::Select(name.string().to_string()),&feedback);}}
        });
    }
    { let tx=tx.clone();let feedback=feedback.clone();clear.connect_clicked(move |_|submit(&tx,Request::Clear,&feedback)); }
    for (button,method,_) in &controls {
        let method=*method;let tx=tx.clone();let feedback=feedback.clone();
        button.connect_clicked(move |_|submit(&tx,Request::Control(method,json!({})),&feedback));
    }
    { let tx=tx.clone();let feedback=feedback.clone();let position=position.clone();seek.connect_clicked(move |_|submit(&tx,Request::Control("playback.seek",json!({"position_secs":position.value()})),&feedback)); }
    { let tx=tx.clone();let feedback=feedback.clone();let volume=volume.clone();set_volume.connect_clicked(move |_|submit(&tx,Request::Control("playback.set_volume",json!({"volume":volume.value()/100.0})),&feedback)); }
    submit(&tx,Request::Discover,&feedback);

    let weak=win.downgrade();
    glib::timeout_add_local(Duration::from_millis(250),move||{
        if weak.upgrade().map(|w|!w.is_visible()).unwrap_or(true){return glib::ControlFlow::Break;}
        // Process a bounded number of replies per tick.
        for _ in 0..8 {
            match results.try_recv() {
                Ok(Response::Browsers(names))=>{
                    browser_model.splice(0,browser_model.n_items(),&[]);
                    for n in names {browser_model.append(&n);}
                    browser_list.set_selected(if browser_model.n_items()>0 {0}else{gtk4::INVALID_LIST_POSITION});
                    confirm.set_active(false);
                    select.set_sensitive(false);
                }
                Ok(Response::Feedback(text))=>feedback.set_text(&text),
                Ok(Response::Status(v))=>{
                    let selected=v["selected"].as_str();
                    let can=v["can_control"].as_bool().unwrap_or(false);
                    let note=if let Some(error)=v["error"].as_str(){format!("Backend unavailable: {error}")}
                    else if let Some(name)=selected {
                        let provenance=if v["source_other"].as_bool()==Some(true){"Different media page"}
                            else if v["source_confirmed"].as_bool()==Some(true){"Apple Music URL reported"}
                            else {"Selected browser; media page not verifiable"};
                        format!("{name} · {provenance} · {}",if can{"Controls available"}else{"Controls unavailable"})
                    } else {"Choose and confirm an active browser media session.".into()};
                    status.set_text(&note);
                    let track=&v["track"];
                    let active=can&&!v["source_other"].as_bool().unwrap_or(false);
                    let track_display=track["title"].as_str().filter(|s|!s.is_empty()).unwrap_or("No selected track");
                    let artist=track["artist"].as_str().unwrap_or("");
                    title.set_text(&format!("{track_display} — {artist}"));
                    progress.set_text(&format!("{} · {:.1} / {:.1} seconds",
                        track["status"].as_str().unwrap_or("Unknown"),
                        track["position_secs"].as_f64().unwrap_or(0.0),track["duration_secs"].as_f64().unwrap_or(0.0)));
                    for (button,_,cap) in &controls {button.set_sensitive(active&&v["capabilities"][*cap].as_bool().unwrap_or(false));}
                    let can_seek=active&&v["capabilities"]["seek"].as_bool().unwrap_or(false);
                    seek.set_sensitive(can_seek);
                    position.set_range(0.0,track["duration_secs"].as_f64().unwrap_or(1.0).max(1.0));
                    set_volume.set_sensitive(active);
                }
                Err(mpsc::TryRecvError::Empty)=>break,
                Err(mpsc::TryRecvError::Disconnected)=>return glib::ControlFlow::Break,
            }
        }
        glib::ControlFlow::Continue
    });
    win.present();
}
