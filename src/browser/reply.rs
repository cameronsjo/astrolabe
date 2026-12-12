//! FORK(callback-guard): guards for WebKit delegate methods that take a
//! completion handler. WebKit requires every handler to be called exactly once:
//! never calling it, or calling it twice, raises an Objective-C exception that
//! stops the app.
//!
//! So the guarded body gets a stand-in handler that passes the first answer on
//! and drops any later one. The safe default (cancel, deny, an error) is sent
//! when the body panics before answering, and also when the last copy of the
//! stand-in is released unanswered: a body that kept it for a sheet whose own
//! code then panicked, or one that forgot to answer.

use std::cell::Cell;
use std::rc::Rc;

use block2::{DynBlock, RcBlock};
use objc2::encode::EncodeArgument;

use crate::fork::guard;

/// The real handler, whether it was answered, and the default to send if not.
struct Pending<F: ?Sized + 'static> {
    callback: String,
    original: RcBlock<F>,
    answered: Cell<bool>,
    fallback: Cell<Option<Box<dyn FnOnce(&DynBlock<F>)>>>,
}

impl<F: ?Sized + 'static> Pending<F> {
    /// Sends the default unless an answer already went.
    fn answer_default(&self, why: &str) {
        if !self.answered.replace(true)
            && let Some(fallback) = self.fallback.take()
        {
            tracing::warn!(target: "herdr_app::guard", "{}: {why}; WebKit got the safe default answer", self.callback);
            // Guarded too: from `Drop` this can run inside the block's release,
            // entered from Objective-C.
            guard::quiet(&self.callback, || fallback(&self.original));
        }
    }
}

impl<F: ?Sized + 'static> Drop for Pending<F> {
    fn drop(&mut self) {
        self.answer_default("the handler was released unanswered");
    }
}

macro_rules! once_reply {
    ($(#[$doc:meta])* $name:ident $(, $arg:ident)*) => {
        $(#[$doc])*
        #[allow(non_snake_case)]
        pub fn $name<$($arg: EncodeArgument + 'static),*>(
            callback: &str,
            handler: &DynBlock<dyn Fn($($arg),*)>,
            fallback: impl FnOnce(&DynBlock<dyn Fn($($arg),*)>) + 'static,
            body: impl FnOnce(&DynBlock<dyn Fn($($arg),*)>),
        ) {
            let pending = Rc::new(Pending {
                callback: callback.to_owned(),
                original: handler.copy(),
                answered: Cell::new(false),
                fallback: Cell::new(Some(Box::new(fallback))),
            });
            let once = {
                let pending = pending.clone();
                RcBlock::new(move |$($arg: $arg),*| {
                    if !pending.answered.replace(true) {
                        pending.original.call(($($arg,)*));
                    }
                })
            };
            guard::run(callback, || pending.answer_default("the callback panicked"), || body(&once));
            // `pending` lives on in `once` and any copy the body kept; the last
            // one released sends the default if nothing answered.
        }
    };
}

once_reply!(
    /// A guarded callback whose handler takes no arguments.
    reply0
);
once_reply!(
    /// A guarded callback whose handler takes one argument.
    reply1, A
);
once_reply!(
    /// A guarded callback whose handler takes two arguments.
    reply2, A, B
);

#[cfg(test)]
mod tests {
    use super::*;

    /// A handler that records every answer it gets.
    fn recorder() -> (RcBlock<dyn Fn(i32)>, Rc<std::cell::RefCell<Vec<i32>>>) {
        let got = Rc::new(std::cell::RefCell::new(Vec::new()));
        let sink = got.clone();
        (RcBlock::new(move |v: i32| sink.borrow_mut().push(v)), got)
    }

    #[test]
    fn an_answer_passes_through_once() {
        let (handler, got) = recorder();
        reply1("t", &handler, |h| h.call((-1,)), |h| {
            h.call((1,));
            h.call((2,));
        });
        assert_eq!(*got.borrow(), [1]);
    }

    #[test]
    fn a_panic_before_answering_gives_the_default() {
        let (handler, got) = recorder();
        reply1("t", &handler, |h| h.call((-1,)), |_| panic!("test panic before the answer"));
        assert_eq!(*got.borrow(), [-1]);
    }

    #[test]
    fn a_panic_after_answering_adds_nothing() {
        let (handler, got) = recorder();
        reply1("t", &handler, |h| h.call((-1,)), |h| {
            h.call((1,));
            panic!("test panic after the answer");
        });
        assert_eq!(*got.borrow(), [1]);
    }

    #[test]
    fn a_kept_handler_answering_after_the_default_is_dropped() {
        let (handler, got) = recorder();
        let kept = std::cell::RefCell::new(None);
        reply1("t", &handler, |h| h.call((-1,)), |h| {
            *kept.borrow_mut() = Some(h.copy());
            panic!("test panic after keeping the handler");
        });
        kept.borrow().as_ref().unwrap().call((5,));
        assert_eq!(*got.borrow(), [-1]);
    }

    #[test]
    fn a_kept_handler_answers_later_when_nothing_failed() {
        let (handler, got) = recorder();
        let kept = std::cell::RefCell::new(None);
        reply1("t", &handler, |h| h.call((-1,)), |h| *kept.borrow_mut() = Some(h.copy()));
        assert!(got.borrow().is_empty());
        kept.borrow().as_ref().unwrap().call((5,));
        assert_eq!(*got.borrow(), [5]);
    }

    #[test]
    fn a_body_that_never_answers_gets_the_default_when_it_returns() {
        let (handler, got) = recorder();
        reply1("t", &handler, |h| h.call((-1,)), |_| {});
        assert_eq!(*got.borrow(), [-1]);
    }

    #[test]
    fn a_kept_handler_released_unanswered_gets_the_default_then() {
        let (handler, got) = recorder();
        let kept = std::cell::RefCell::new(None);
        reply1("t", &handler, |h| h.call((-1,)), |h| *kept.borrow_mut() = Some(h.copy()));
        assert!(got.borrow().is_empty(), "answered while a copy was still kept");
        kept.borrow_mut().take();
        assert_eq!(*got.borrow(), [-1]);
    }

    #[test]
    fn reply0_and_reply2_answer_once_too() {
        let count = Rc::new(Cell::new(0));
        let c = count.clone();
        let zero = RcBlock::new(move || c.set(c.get() + 1));
        reply0("t", &zero, |h| h.call(()), |_| panic!("test panic in reply0"));
        assert_eq!(count.get(), 1);

        let pairs = Rc::new(std::cell::RefCell::new(Vec::new()));
        let p = pairs.clone();
        let two = RcBlock::new(move |a: i32, b: i32| p.borrow_mut().push((a, b)));
        reply2("t", &two, |h| h.call((0, 0)), |h| h.call((1, 2)));
        assert_eq!(*pairs.borrow(), [(1, 2)]);
    }
}
