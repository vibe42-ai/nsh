//! Which view has the input method: the one with the keyboard focus in the
//! active window, and no other.
//!
//! A Wayland display has one text input focus, which all the windows of an
//! app share, and GTK gives it to the context that last said `focus_in`.
//! Its key controllers say so for a focus that moves in any window, and only
//! then, which leaves a caret in a field that composes nothing until the
//! user switches windows and back:
//!
//! - a field focused in a window in the background takes the input method
//!   from the view being typed in;
//! - a field focused before its window is active does not take it as the
//!   window becomes active.
//!
//! So one place decides ([`settle`]), as the focus or the activity of a
//! window changes ([`watch`]). GTK's text widgets keep their context on their
//! key controller, where it is found. A view that hands its keys to a context
//! itself names it with [`set_input_method`] and leaves `focus_in` and
//! `focus_out` to this module, so in the background it takes nothing.

use std::cell::RefCell;

use gtk4::{self as gtk, glib, prelude::*};

use crate::text_input::im_context;

/// The display's, as its text input focus is: on GTK's one thread.
#[derive(Default)]
struct InputMethod {
    /// The views that named their context, and it.
    named: RefCell<Vec<(glib::WeakRef<gtk::Widget>, glib::WeakRef<gtk::IMContext>)>>,
    /// The named context that has the input method. A text widget's is not
    /// kept here: GTK takes it from the widget that loses the focus.
    holder: glib::WeakRef<gtk::IMContext>,
}

thread_local! {
    static INPUT_METHOD: InputMethod = InputMethod::default();
}

/// Has the input method type through `context` while `view`, or a widget in
/// it, has the keyboard focus in the active window; `None`: through none.
///
/// For a native view that hands its keys to the context itself
/// (`gtk_im_context_filter_keypress`), a terminal or a remote screen, which
/// then calls neither `focus_in` nor `focus_out`: the windows of an app share
/// one input method, and a view that takes it on its own loses it to a field
/// focused in another window. Keeps neither alive.
pub fn set_input_method(view: &gtk::Widget, context: Option<&gtk::IMContext>) {
    INPUT_METHOD.with(|im| {
        let mut named = im.named.borrow_mut();
        named.retain(|(v, c)| c.upgrade().is_some() && v.upgrade().is_some_and(|v| v != *view));
        if let Some(context) = context {
            named.push((view.downgrade(), context.downgrade()));
        }
    });
    settle();
}

/// Follows the focus and the activity of `window`.
pub(crate) fn watch(window: &gtk::Window) {
    window.connect_is_active_notify(|window| {
        if window.is_active() {
            settle();
        } else {
            // GTK's native popovers can briefly deactivate and reactivate
            // the host while taking their grab: a composition outlives that.
            glib::idle_add_local_once(settle);
        }
    });
    window.connect_focus_widget_notify(|window| {
        if !window.is_active()
            && let Some(taker) = GtkWindowExt::focus(window).and_then(|focus| im_context(&focus))
        {
            // The field's key controller has just given it the input method.
            taker.focus_out();
            // The Fcitx module has a second `focus_in` do nothing before a
            // `focus_out`.
            if let Some((context, _)) = active_context() {
                context.focus_out();
            }
        }
        settle();
    });
}

/// Gives the input method to the focus of the active window.
fn settle() {
    let next = active_context();
    let named = next
        .as_ref()
        .and_then(|(context, named)| named.then_some(context));
    let previous = INPUT_METHOD.with(|im| {
        let previous = im.holder.upgrade();
        // Before the calls below: the contexts' signals may come back here.
        im.holder.set(named);
        previous
    });
    if let Some(previous) = previous.filter(|previous| Some(previous) != named) {
        previous.focus_out();
    }
    if let Some((context, _)) = next {
        context.focus_in();
    }
}

/// The context of the focus of the active window, and whether a view named
/// it (else it is a text widget's).
fn active_context() -> Option<(gtk::IMContext, bool)> {
    let window = gtk::Window::toplevels()
        .into_iter()
        .flatten()
        .filter_map(|window| window.downcast::<gtk::Window>().ok())
        // Before GTK 4.18 a window hidden while active stays `is-active`
        // (`gtk_window_unmap` does not clear it): the window being typed
        // in is then a second active one.
        .find(|window| window.is_active() && window.is_mapped())?;
    let focus = GtkWindowExt::focus(&window)?;
    if let Some(context) = im_context(&focus) {
        return Some((context, false));
    }
    INPUT_METHOD.with(|im| {
        im.named.borrow().iter().find_map(|(view, context)| {
            let view = view.upgrade()?;
            (view == focus || focus.is_ancestor(&view))
                .then(|| context.upgrade())
                .flatten()
                .map(|context| (context, true))
        })
    })
}

#[cfg(all(test, feature = "dev"))]
mod tests {
    use std::cell::{Cell, RefCell};

    use gtk4::subclass::prelude::*;

    use super::*;
    use crate::gtk_test::{run, wait_until, x11};

    thread_local! {
        /// The one text input focus of a Wayland display, as GTK's context
        /// for it keeps it (`gtkimcontextwayland.c`): the last to say
        /// `focus_in` has it, and only it can let go.
        static CURRENT: RefCell<Option<gtk::IMContext>> = const { RefCell::new(None) };
    }

    #[derive(Default)]
    pub struct Imp {
        /// As the Fcitx module keeps it: a second `focus_in` does nothing.
        focused: Cell<bool>,
        taken: Cell<u32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Imp {
        const NAME: &'static str = "NshTestSharedIm";
        type Type = Im;
        type ParentType = gtk::IMContext;
    }

    impl ObjectImpl for Imp {}

    impl IMContextImpl for Imp {
        fn focus_in(&self) {
            if !self.focused.replace(true) {
                self.taken.set(self.taken.get() + 1);
                CURRENT.set(Some(self.obj().clone().upcast()));
            }
        }

        fn focus_out(&self) {
            self.focused.set(false);
            let this = self.obj().clone().upcast::<gtk::IMContext>();
            CURRENT.with_borrow_mut(|current| {
                current.take_if(|current| *current == this);
            });
        }
    }

    glib::wrapper! {
        pub struct Im(ObjectSubclass<Imp>) @extends gtk::IMContext;
    }

    impl Im {
        fn new() -> Self {
            glib::Object::new()
        }

        fn current(&self) -> bool {
            CURRENT.with_borrow(|current| {
                current.as_ref() == Some(self.upcast_ref::<gtk::IMContext>())
            })
        }
    }

    /// A window with a button, which has the focus first, and `view`.
    fn window(view: &impl IsA<gtk::Widget>) -> (gtk::Window, gtk::Button) {
        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let button = gtk::Button::new();
        content.append(&button);
        content.append(view);
        let window = gtk::Window::new();
        watch(&window);
        window.set_child(Some(&content));
        window.present();
        assert!(wait_until(|| view.is_mapped()));
        button.grab_focus();
        (window, button)
    }

    /// A text widget that types through `im`.
    fn field(im: &Im) -> gtk::TextView {
        let field = gtk::TextView::new();
        for controller in field.observe_controllers().into_iter().flatten() {
            if let Ok(keys) = controller.downcast::<gtk::EventControllerKey>()
                && keys.im_context().is_some()
            {
                keys.set_im_context(Some(im));
            }
        }
        field
    }

    /// A view that hands its keys to `im` itself.
    fn own(im: &Im) -> gtk::DrawingArea {
        let view = gtk::DrawingArea::new();
        view.set_focusable(true);
        view.set_size_request(50, 50);
        set_input_method(view.upcast_ref(), Some(im.upcast_ref()));
        view
    }

    fn activate(window: &gtk::Window) {
        crate::xtest::Xtest::with(|x| x.focus(window)).expect("real XTest is required");
        assert!(wait_until(|| window.is_active()));
    }

    /// Runs `f` with two windows: a view typing through the first context,
    /// and one through the second. Each kind of view in either place.
    fn each(f: fn(&gtk::Window, &gtk::Widget, &Im, &gtk::Window, &gtk::Widget, &Im)) {
        run(move || {
            if !x11() {
                return;
            }
            for (first_own, second_own) in
                [(false, false), (false, true), (true, false), (true, true)]
            {
                let (a, b) = (Im::new(), Im::new());
                let make = |own_view: bool, im: &Im| -> gtk::Widget {
                    if own_view {
                        own(im).upcast()
                    } else {
                        field(im).upcast()
                    }
                };
                let (first, second) = (make(first_own, &a), make(second_own, &b));
                let (w1, _) = window(&first);
                let (w2, _) = window(&second);
                f(&w1, &first, &a, &w2, &second, &b);
                w1.destroy();
                w2.destroy();
                CURRENT.set(None);
            }
        });
    }

    #[test]
    fn a_view_focused_in_the_background_leaves_the_input_method_to_the_one_typed_in() {
        each(|w1, first, a, _, second, b| {
            activate(w1);
            first.grab_focus();
            assert!(wait_until(|| a.current()));
            second.grab_focus();
            assert!(a.current() && !b.current());
        });
    }

    #[test]
    fn a_view_focused_before_its_window_is_active_has_the_input_method_once_it_is() {
        each(|w1, first, a, w2, second, b| {
            activate(w1);
            first.grab_focus();
            second.grab_focus();
            activate(w2);
            assert!(wait_until(|| b.current()), "the second window's");
            activate(w1);
            assert!(wait_until(|| a.current()), "back in the first");
            assert!(!b.current());
        });
    }

    #[test]
    fn a_view_that_names_no_context_any_more_gives_the_input_method_up() {
        run(|| {
            if !x11() {
                return;
            }
            let im = Im::new();
            let view = own(&im);
            let (window, button) = window(&view);
            activate(&window);
            view.grab_focus();
            assert!(wait_until(|| im.current()));
            // Focused all along: naming one again takes it at once.
            set_input_method(view.upcast_ref(), None);
            assert!(!im.current());
            set_input_method(view.upcast_ref(), Some(im.upcast_ref()));
            assert!(im.current());
            button.grab_focus();
            assert!(!im.current(), "with the focus elsewhere in the window");
            window.destroy();
        });
    }

    /// A composition in the active window is not interrupted by a view that
    /// takes no input method in the background.
    #[test]
    fn a_background_view_with_its_own_context_does_not_restart_the_one_in_use() {
        run(|| {
            if !x11() {
                return;
            }
            let (a, b) = (Im::new(), Im::new());
            let (first, second) = (field(&a), own(&b));
            let ((w1, _), (w2, _)) = (window(&first), window(&second));
            activate(&w1);
            first.grab_focus();
            assert!(wait_until(|| a.current()));
            let taken = a.imp().taken.get();
            second.grab_focus();
            assert_eq!(a.imp().taken.get(), taken);
            assert_eq!(b.imp().taken.get(), 0);
            w1.destroy();
            w2.destroy();
        });
    }
}
