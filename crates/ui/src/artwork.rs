use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::Picture;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

static ART_CACHE: OnceLock<Mutex<HashMap<String, Vec<u8>>>> = OnceLock::new();

fn cache() -> &'static Mutex<HashMap<String, Vec<u8>>> {
    ART_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Resolves an Apple Music artwork template URL (`{w}x{h}`) to a crisp target size.
pub fn resolve_artwork_url(template: &str, size: u32) -> String {
    if template.is_empty() {
        return String::new();
    }
    let s = size.to_string();
    template.replace("{w}", &s).replace("{h}", &s)
}

/// Asynchronously downloads (or serves from bounded RAM cache) an artwork image
/// and paints it cleanly into a `gtk4::Picture` on the GTK main thread.
pub fn load_picture_async(pic: &Picture, url: String) {
    if url.is_empty() {
        return;
    }

    // Fast path: already cached in memory
    if let Ok(guard) = cache().lock() {
        if let Some(bytes) = guard.get(&url) {
            if let Ok(tex) = gdk::Texture::from_bytes(&glib::Bytes::from(bytes)) {
                pic.set_paintable(Some(&tex));
            }
            return;
        }
    }

    let pic_weak = pic.downgrade();
    let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();

    std::thread::spawn(move || {
        let client = reqwest::blocking::Client::builder()
            .timeout(std::time::Duration::from_secs(6))
            .build();
        let Ok(client) = client else { return };
        let Ok(resp) = client.get(&url).send() else { return };
        let Ok(bytes) = resp.bytes() else { return };
        let vec = bytes.to_vec();
        if let Ok(mut guard) = cache().lock() {
            // Keep memory bounded (max ~80 thumbnails)
            if guard.len() >= 80 {
                guard.clear();
            }
            guard.insert(url, vec.clone());
        }
        let _ = tx.send(vec);
    });

    glib::timeout_add_local(std::time::Duration::from_millis(60), move || {
        if let Ok(bytes) = rx.try_recv() {
            if let Some(p) = pic_weak.upgrade() {
                if let Ok(tex) = gdk::Texture::from_bytes(&glib::Bytes::from(&bytes)) {
                    p.set_paintable(Some(&tex));
                }
            }
            return glib::ControlFlow::Break;
        }
        if pic_weak.upgrade().is_none() {
            return glib::ControlFlow::Break;
        }
        glib::ControlFlow::Continue
    });
}
