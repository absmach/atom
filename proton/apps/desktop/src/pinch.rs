//! A pinch on the touchpad, given to the page.
//!
//! Browsers offer a pinch to the page first, as a wheel turned with Ctrl, and
//! the canvas and the diagram zoom by it. WebKitGTK offers nothing: it makes
//! the whole page larger. So its own gesture is taken from it here, and what
//! the fingers do comes to the page as in a browser.

use gtk::glib::{self, gobject_ffi as gobject, translate::*};
use gtk::{ffi::GtkGestureZoom, gio::Cancellable, prelude::*, GestureZoom};
use std::cell::Cell;
use std::rc::Rc;
use webkit2gtk::{WebView, WebViewExt as _};

/// Where WebKit keeps its gesture on the view.
const OWN: &std::ffi::CStr = c"wk-view-zoom-gesture";

/// The pixels of a wheel that the canvas takes for e times as near, as
/// `NEARER` in its `board.ts` says: what is under the fingers stays there.
const NEARER: f64 = 500.;

pub fn to_page(view: &WebView) {
    let Some(gesture) = taken(view) else {
        return;
    };
    let last = Rc::new(Cell::new(1.));
    let from = last.clone();
    gesture.connect_begin(move |_, _| from.set(1.));
    let view = view.downgrade();
    gesture.connect_scale_changed(move |gesture, scale| {
        let (Some(view), Some((x, y))) = (view.upgrade(), gesture.bounding_box_center()) else {
            return;
        };
        let by = -NEARER * (scale / last.replace(scale)).ln();
        if by.is_finite() && by != 0. {
            let turn = wheel(x, y, by);
            view.evaluate_javascript(&turn, None, None, Cancellable::NONE, |_| {});
        }
    });
}

/// WebKit's gesture without what WebKit does by it; `None` when this WebKit
/// has none by that name, or does not hear it as is expected here.
fn taken(view: &WebView) -> Option<GestureZoom> {
    let of: *mut gobject::GObject = view.upcast_ref::<glib::Object>().to_glib_none().0;
    // SAFETY: the view keeps a gesture under that name, or nothing, and its
    // handlers have the view as their data.
    unsafe {
        let gesture: *mut GtkGestureZoom = gobject::g_object_get_data(of, OWN.as_ptr()).cast();
        let gesture: Option<GestureZoom> = from_glib_none(gesture);
        let gesture = gesture?;
        let gone = gobject::g_signal_handlers_disconnect_matched(
            gesture.upcast_ref::<glib::Object>().to_glib_none().0,
            gobject::G_SIGNAL_MATCH_DATA,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            of.cast(),
        );
        (gone > 0).then_some(gesture)
    }
}

/// What turns the wheel at a place of the page, within its elements' own
/// trees too. A page that does nothing by it does not scroll either, as it is
/// an event of a script.
fn wheel(x: f64, y: f64, by: f64) -> String {
    format!(
        "{{
            const [x, y] = [{x}, {y}];
            let at = document.elementFromPoint(x, y);
            for (let in_it; (in_it = at?.shadowRoot?.elementFromPoint(x, y)) && in_it !== at; )
                at = in_it;
            at?.dispatchEvent(new WheelEvent('wheel', {{
                bubbles: true, cancelable: true, composed: true, view: window,
                ctrlKey: true, deltaY: {by}, clientX: x, clientY: y,
            }}));
        }}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtk::gdk;
    use std::time::{Duration, Instant};

    const PAGE: &str =
        "<body style='margin: 0'><x-board style='display: block; width: 300px'></x-board><script>
        const board = document.querySelector('x-board');
        board.attachShadow({ mode: 'open' }).innerHTML =
            `<div style='height: 600px'></div>`;
        let near = 1, at = '';
        board.addEventListener('wheel', (e) => {
            e.preventDefault();
            if (!e.ctrlKey) return;
            near *= Math.exp(-e.deltaY / 500);
            at = `${e.clientX},${e.clientY} in ${e.composedPath()[0].localName}`;
        });
    </script>";

    fn turn_for(ms: u64) {
        let end = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < end {
            while gtk::events_pending() {
                gtk::main_iteration();
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Two fingers on a touchpad, with the pointer at (`x`, `y`).
    fn pinch(view: &WebView, x: f64, y: f64, scales: &[f64]) {
        let window = view.window().unwrap();
        let pointer = view.display().default_seat().unwrap().pointer().unwrap();
        let last = scales.len() - 1;
        for (i, scale) in scales.iter().enumerate() {
            let mut event = gdk::Event::new(gdk::EventType::TouchpadPinch);
            // SAFETY: an event of this type has these, and owns its window.
            unsafe {
                let event: *mut gdk::ffi::GdkEvent = event.to_glib_none_mut().0;
                let pinch = &mut (*event).touchpad_pinch;
                pinch.window = window.to_glib_full();
                pinch.phase = if i == 0 {
                    0
                } else if i == last {
                    2
                } else {
                    1
                };
                pinch.n_fingers = 2;
                pinch.time = 1000 + 10 * i as u32;
                (pinch.x, pinch.y, pinch.scale) = (x, y, *scale);
            }
            event.set_device(Some(&pointer));
            gtk::main_do_event(&mut event);
            turn_for(20);
        }
        turn_for(300);
    }

    /// How large the whole page is, how near its board, and where it heard so.
    fn seen(view: &WebView) -> (f64, f64, String) {
        let say = "document.title = [visualViewport.scale, near, at].join('|')";
        view.evaluate_javascript(say, None, None, Cancellable::NONE, |_| {});
        turn_for(300);
        let title = view.title().unwrap();
        let said: Vec<&str> = title.split('|').collect();
        (
            said[0].parse().unwrap(),
            said[1].parse().unwrap(),
            said[2].into(),
        )
    }

    #[test]
    #[ignore = "needs a display: xvfb-run cargo test -p proton-desktop -- --ignored"]
    fn a_pinch_makes_the_board_larger_and_not_the_page() {
        gtk::init().unwrap();
        let view = WebView::new();
        let window = gtk::Window::new(gtk::WindowType::Toplevel);
        window.set_default_size(800, 600);
        window.add(&view);
        window.show_all();
        view.load_html(PAGE, None);
        turn_for(1500);

        // As WebKit has it: this is what goes wrong.
        pinch(&view, 100., 200., &[1., 1.2, 1.5, 2., 2.]);
        let (page, near, _) = seen(&view);
        assert!(page > 1.5 && near == 1., "{page} {near}");
        pinch(&view, 100., 200., &[1., 0.6, 0.3, 0.3]);
        assert_eq!(seen(&view).0, 1.);

        to_page(&view);
        for _ in 0..2 {
            pinch(&view, 100., 200., &[1., 1.2, 1.5, 2., 2.]);
        }
        let (page, near, at) = seen(&view);
        assert_eq!((page, at.as_str()), (1., "100,200 in div"));
        assert!((near - 4.).abs() < 0.01, "twice as near, twice: {near}");
        // Beside the board nothing comes of it.
        pinch(&view, 600., 200., &[1., 2., 2.]);
        assert_eq!(seen(&view), (page, near, at));
    }
}
