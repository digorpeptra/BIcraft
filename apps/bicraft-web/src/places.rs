//! The places for event streams that the pages of one server share in a browser: it opens six connections to a
//! server over HTTP/1.1, every window and tab together, and a stream holds one for as long as its page is open.
//! A page that finds no place looks now and then instead (`Browser::look`).
//!
//! The places are the browser's own locks (the Web Locks API), by name: a page that is closed or fails gives its
//! own back without a word, and another site sees none of them.
//!
//! Role: limit http session (wasm)

use std::cell::RefCell;
use std::rc::Rc;

use js_sys::{Function, Object, Promise, Reflect};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;

use crate::protocol::PLACE_NAME;

/// A place, given back when it is dropped.
pub struct Place(Function);

impl Drop for Place {
    fn drop(&mut self) {
        let _ = self.0.call0(&JsValue::NULL);
    }
}

pub enum Taken {
    Place(Place),
    /// Other pages have them all.
    Full,
    /// This browser has no locks here (a page over plain HTTP from another computer): nothing is shared.
    NoLocks,
}

/// Takes the first free place of `numbers`.
pub async fn take(numbers: impl IntoIterator<Item = u32>) -> Taken {
    let Some(locks) = locks() else {
        return Taken::NoLocks;
    };
    for n in numbers {
        match one(&locks, &format!("{PLACE_NAME} {n}")).await {
            None => return Taken::NoLocks,
            Some(free) => {
                if let Some(place) = free {
                    return Taken::Place(place);
                }
            }
        }
    }
    Taken::Full
}

fn locks() -> Option<JsValue> {
    let navigator = web_sys::window()?.navigator();
    let locks = Reflect::get(&navigator, &"locks".into()).ok()?;
    locks.is_object().then_some(locks)
}

/// The lock `name` if it is free: held until the promise its callback gave is settled, which the place does.
/// `None`: the browser refuses locks to this page.
async fn one(locks: &JsValue, name: &str) -> Option<Option<Place>> {
    let request: Function = Reflect::get(locks, &"request".into()).ok()?.dyn_into().ok()?;
    let options = Object::new();
    Reflect::set(&options, &"ifAvailable".into(), &JsValue::TRUE).ok()?;
    // what the browser answers: the function that gives the lock back, or null
    let answer: Rc<RefCell<Option<Function>>> = Rc::default();
    let told = Promise::new(&mut |resolve, _| {
        answer.replace(Some(resolve));
    });
    let tell = answer.take()?;
    let given = Closure::once_into_js({
        let tell = tell.clone();
        move |lock: JsValue| -> JsValue {
            if lock.is_null() || lock.is_undefined() {
                let _ = tell.call1(&JsValue::NULL, &JsValue::NULL);
                return JsValue::UNDEFINED;
            }
            Promise::new(&mut |release, _| {
                let _ = tell.call1(&JsValue::NULL, &release);
            })
            .into()
        }
    });
    let asked: Promise = request
        .call3(locks, &name.into(), &options, &given)
        .ok()?
        .dyn_into()
        .ok()?;
    // (refused: nothing else would answer)
    let refused = Closure::once_into_js(move |_: JsValue| {
        let _ = tell.call1(&JsValue::NULL, &JsValue::FALSE);
    });
    let then: Function = Reflect::get(&asked, &"then".into()).ok()?.dyn_into().ok()?;
    then.call2(&asked, &JsValue::UNDEFINED, &refused).ok()?;
    match JsFuture::from(told).await.ok()? {
        free if free.is_null() => Some(None),
        free => free.dyn_into().ok().map(|f| Some(Place(f))),
    }
}
