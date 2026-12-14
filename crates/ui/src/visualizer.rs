use am_theming::parse_hex_tuple;
use gtk4::prelude::*;
use gtk4::DrawingArea;
use std::cell::RefCell;
use std::rc::Rc;

pub struct FftVisualizer {
    pub area: DrawingArea,
    bars: Rc<RefCell<Vec<f32>>>,
    accent: Rc<RefCell<(f64, f64, f64)>>,
}

impl FftVisualizer {
    pub fn new(width: i32, height: i32) -> Self {
        let area = DrawingArea::new();
        area.set_content_width(width);
        area.set_content_height(height);

        let bars = Rc::new(RefCell::new(vec![0.05_f32; 24]));
        let accent = Rc::new(RefCell::new((0.98, 0.14, 0.23)));

        let b_clone = bars.clone();
        let a_clone = accent.clone();
        area.set_draw_func(move |_area, cr, w, h| {
            let data = b_clone.borrow();
            let (r, g, b) = *a_clone.borrow();
            let n = data.len().max(1);
            let gap = 3.0;
            let bar_w = ((w as f64) - gap * ((n - 1) as f64)) / (n as f64);
            let bar_w = bar_w.max(2.0);

            for (i, &val) in data.iter().enumerate() {
                let clamped = val.clamp(0.06, 1.0) as f64;
                let bh = (h as f64) * clamped;
                let x = (i as f64) * (bar_w + gap);
                let y = (h as f64) - bh;
                let alpha = 0.45 + 0.55 * clamped;

                cr.set_source_rgba(r, g, b, alpha);
                let rad = (bar_w / 2.0).min(3.0);
                cr.new_sub_path();
                cr.arc(x + bar_w - rad, y + rad, rad, -std::f64::consts::FRAC_PI_2, 0.0);
                cr.arc(x + bar_w - rad, y + bh - rad, rad, 0.0, std::f64::consts::FRAC_PI_2);
                cr.arc(x + rad, y + bh - rad, rad, std::f64::consts::FRAC_PI_2, std::f64::consts::PI);
                cr.arc(x + rad, y + rad, rad, std::f64::consts::PI, 3.0 * std::f64::consts::FRAC_PI_2);
                cr.close_path();
                let _ = cr.fill();
            }
        });

        Self { area, bars, accent }
    }

    pub fn update_bars(&self, new_bars: &[f32]) {
        if !new_bars.is_empty() {
            *self.bars.borrow_mut() = new_bars.to_vec();
            self.area.queue_draw();
        }
    }

    pub fn set_accent_hex(&self, hex: &str) {
        if let Some((r, g, b)) = parse_hex_tuple(hex) {
            *self.accent.borrow_mut() = (r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0);
            self.area.queue_draw();
        }
    }
}
