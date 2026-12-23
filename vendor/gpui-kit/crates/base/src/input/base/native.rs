#[cfg(target_os = "macos")]
mod macos {
    use std::{
        cell::{Cell, RefCell},
        collections::HashMap,
        ffi::{CStr, c_void},
        marker::{PhantomData, PhantomPinned},
        mem, ptr,
        sync::Once,
    };

    use futures::channel::oneshot;
    use gpui::{Action, Pixels, Point, Window};
    use objc2::{
        ffi, msg_send,
        rc::{Retained, autoreleasepool},
        runtime::{AnyClass, AnyObject, AnyProtocol, Imp, Sel},
        sel,
    };
    use objc2_foundation::{NSPoint, NSRect, NSString};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    use super::{NativeMenu, NativeMenuItem};

    #[repr(C)]
    struct DispatchQueueOpaque {
        _data: [u8; 0],
        _marker: PhantomData<(*mut u8, PhantomPinned)>,
    }

    unsafe extern "C" {
        static _dispatch_main_q: DispatchQueueOpaque;
        fn dispatch_async_f(
            queue: *const c_void,
            context: *mut c_void,
            work: extern "C" fn(*mut c_void),
        );
    }

    static INSTALL_TEXT_CONTENT: Once = Once::new();
    static REGISTER_MENU_TARGET: Once = Once::new();

    thread_local! {
        static CONTENT_TYPES: RefCell<HashMap<usize, Retained<NSString>>> =
            RefCell::new(HashMap::new());
        static SELECTED_MENU_TAG: Cell<Option<isize>> = const { Cell::new(None) };
    }

    pub fn set_text_content_type(window: &Window, content_type: Option<&str>) {
        let Some(view) = ns_view(window) else {
            return;
        };

        INSTALL_TEXT_CONTENT.call_once(|| install_text_content(view));
        if view
            .class()
            .instance_method(sel!(setContentType:))
            .is_none()
        {
            return;
        }

        let ns_content_type = content_type.map(NSString::from_str);
        let ns_content_type = ns_content_type.as_ref().map_or(ptr::null_mut(), |value| {
            Retained::as_ptr(value).cast_mut().cast::<AnyObject>()
        });

        unsafe {
            let _: () = msg_send![view, setContentType: ns_content_type];
        }
    }

    fn ns_view(window: &Window) -> Option<&AnyObject> {
        let handle = HasWindowHandle::window_handle(window).ok()?;
        let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
            return None;
        };

        Some(unsafe { &*(handle.ns_view.as_ptr() as *const AnyObject) })
    }

    fn install_text_content(view: &AnyObject) {
        let class = view.class();
        let class = class as *const _ as *mut _;

        unsafe {
            let protocol = AnyProtocol::get(c"NSTextContent");
            if let Some(protocol) = protocol {
                ffi::class_addProtocol(class, protocol);
            }

            let content_type_imp: Imp = mem::transmute(
                content_type as unsafe extern "C-unwind" fn(&AnyObject, Sel) -> *mut AnyObject,
            );
            let set_content_type_imp: Imp = mem::transmute(
                set_content_type as unsafe extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject),
            );

            ffi::class_addMethod(class, sel!(contentType), content_type_imp, c"@@:".as_ptr());
            ffi::class_addMethod(
                class,
                sel!(setContentType:),
                set_content_type_imp,
                c"v@:@".as_ptr(),
            );
        }
    }

    unsafe extern "C-unwind" fn content_type(this: &AnyObject, _: Sel) -> *mut AnyObject {
        let key = this as *const _ as usize;
        CONTENT_TYPES.with(|content_types| {
            content_types
                .borrow()
                .get(&key)
                .map_or(ptr::null_mut(), |value| {
                    Retained::as_ptr(value).cast_mut().cast::<AnyObject>()
                })
        })
    }

    unsafe extern "C-unwind" fn set_content_type(this: &AnyObject, _: Sel, value: *mut AnyObject) {
        let key = this as *const _ as usize;
        CONTENT_TYPES.with(|content_types| {
            let mut content_types = content_types.borrow_mut();
            if value.is_null() {
                content_types.remove(&key);
            } else if let Some(value) = unsafe { Retained::retain(value.cast::<NSString>()) } {
                content_types.insert(key, value);
            }
        });
    }

    // FORK(spellcheck): schedule the native macOS NSMenu onto the next main-queue
    // turn outside any GPUI App borrow so AppKit's modal tracking loop never
    // nests inside `flush_effects` or an active window borrow.
    enum MenuItemSpec {
        Separator,
        Action { label: String, disabled: bool },
    }

    struct PendingMenuPayload {
        // Retained NSView pointer; only accessed and released on the main thread.
        view: *mut AnyObject,
        location: NSPoint,
        items: Vec<MenuItemSpec>,
        sender: oneshot::Sender<Option<usize>>,
    }

    // SAFETY: `PendingMenuPayload` is only dispatched via `dispatch_async_f` onto
    // `_dispatch_main_q`, so `view` is accessed and released strictly on the main thread.
    unsafe impl Send for PendingMenuPayload {}

    pub(crate) struct PendingContextMenu {
        receiver: oneshot::Receiver<Option<usize>>,
        actions: Vec<Option<Box<dyn Action>>>,
    }

    impl PendingContextMenu {
        pub(crate) async fn wait_for_action(mut self) -> Option<Box<dyn Action>> {
            let index = self.receiver.await.ok()??;
            self.actions.get_mut(index)?.take()
        }
    }

    pub(crate) fn schedule_context_menu(
        window: &Window,
        position: Point<Pixels>,
        menu: NativeMenu,
    ) -> Option<PendingContextMenu> {
        if menu.items.is_empty() || !is_main_thread() {
            return None;
        }
        let view_ref = ns_view(window)?;
        let retained_view =
            unsafe { Retained::retain(view_ref as *const AnyObject as *mut AnyObject) }?;
        let is_flipped: bool = unsafe { msg_send![&*retained_view, isFlipped] };
        let y = if is_flipped {
            f32::from(position.y) as f64
        } else {
            let bounds: NSRect = unsafe { msg_send![&*retained_view, bounds] };
            bounds.size.height - f32::from(position.y) as f64
        };
        let location = NSPoint::new(f32::from(position.x) as f64, y);

        let mut items = Vec::with_capacity(menu.items.len());
        let mut actions = Vec::with_capacity(menu.items.len());
        for item in menu.items {
            match item {
                NativeMenuItem::Separator => {
                    items.push(MenuItemSpec::Separator);
                    actions.push(None);
                }
                NativeMenuItem::Action {
                    label,
                    disabled,
                    action,
                } => {
                    items.push(MenuItemSpec::Action {
                        label: label.to_string(),
                        disabled,
                    });
                    actions.push(Some(action));
                }
            }
        }

        let (sender, receiver) = oneshot::channel();
        let payload = Box::new(PendingMenuPayload {
            view: Retained::into_raw(retained_view),
            location,
            items,
            sender,
        });
        unsafe {
            dispatch_async_f(
                (&raw const _dispatch_main_q).cast::<c_void>(),
                Box::into_raw(payload).cast::<c_void>(),
                run_context_menu_on_main_queue,
            );
        }

        Some(PendingContextMenu { receiver, actions })
    }

    extern "C" fn run_context_menu_on_main_queue(context: *mut c_void) {
        if context.is_null() {
            return;
        }
        let payload = unsafe { Box::from_raw(context.cast::<PendingMenuPayload>()) };
        let view = unsafe { Retained::from_raw(payload.view) };
        let Some(view) = view else {
            let _ = payload.sender.send(None);
            return;
        };

        let selected = autoreleasepool(|_| {
            // Skip presentation if the view was detached before this turn ran.
            let ns_window: *mut AnyObject = unsafe { msg_send![&*view, window] };
            if ns_window.is_null() {
                return None;
            }
            let target_cls = menu_target_class()?;
            let menu_cls = AnyClass::get(c"NSMenu")?;
            let menu_item_cls = AnyClass::get(c"NSMenuItem")?;

            // Declare `target` before `ns_menu` and `ns_items` so `target`
            // outlives every item referencing it.
            let target: *mut AnyObject = unsafe { msg_send![target_cls, alloc] };
            let target: *mut AnyObject = unsafe { msg_send![target, init] };
            let target = unsafe { Retained::from_raw(target) }?;
            let target_ptr = Retained::as_ptr(&target).cast_mut();

            let empty = NSString::from_str("");
            let ns_menu: *mut AnyObject = unsafe { msg_send![menu_cls, alloc] };
            let ns_menu: *mut AnyObject = unsafe { msg_send![ns_menu, initWithTitle: &*empty] };
            let ns_menu = unsafe { Retained::from_raw(ns_menu) }?;
            unsafe {
                let _: () = msg_send![&*ns_menu, setAutoenablesItems: false];
            }

            let mut ns_items: Vec<Retained<AnyObject>> = Vec::with_capacity(payload.items.len());
            for (index, item) in payload.items.iter().enumerate() {
                match item {
                    MenuItemSpec::Separator => {
                        let sep: *mut AnyObject = unsafe { msg_send![menu_item_cls, separatorItem] };
                        if !sep.is_null() {
                            unsafe {
                                let _: () = msg_send![&*ns_menu, addItem: sep];
                            }
                        }
                    }
                    MenuItemSpec::Action { label, disabled } => {
                        let title = NSString::from_str(label);
                        let raw_item: *mut AnyObject = unsafe { msg_send![menu_item_cls, alloc] };
                        let raw_item: *mut AnyObject = unsafe {
                            msg_send![
                                raw_item,
                                initWithTitle: &*title,
                                action: sel!(menuItemSelected:),
                                keyEquivalent: &*empty,
                            ]
                        };
                        let Some(ns_item) = (unsafe { Retained::from_raw(raw_item) }) else {
                            continue;
                        };
                        unsafe {
                            let _: () = msg_send![&*ns_item, setTarget: target_ptr];
                            let _: () = msg_send![&*ns_item, setEnabled: !*disabled];
                            let _: () = msg_send![&*ns_item, setTag: index as isize];
                            let _: () = msg_send![&*ns_menu, addItem: &*ns_item];
                        }
                        ns_items.push(ns_item);
                    }
                }
            }

            let previous_tag = SELECTED_MENU_TAG.with(|cell| cell.replace(None));
            let _: bool = unsafe {
                msg_send![
                    &*ns_menu,
                    popUpMenuPositioningItem: ptr::null::<AnyObject>(),
                    atLocation: payload.location,
                    inView: &*view,
                ]
            };
            let selected_tag = SELECTED_MENU_TAG.with(|cell| cell.replace(previous_tag));

            // Clear `target` on every item before dropping `ns_menu` or `target`
            // so AppKit's unretained target pointer can never dangle.
            for ns_item in &ns_items {
                unsafe {
                    let _: () = msg_send![&**ns_item, setTarget: ptr::null::<AnyObject>()];
                }
            }
            drop(ns_items);
            drop(ns_menu);
            drop(target);

            usize::try_from(selected_tag?).ok()
        });

        drop(view);
        let _ = payload.sender.send(selected);
    }

    fn is_main_thread() -> bool {
        let Some(cls) = AnyClass::get(c"NSThread") else {
            return false;
        };
        unsafe { msg_send![cls, isMainThread] }
    }

    fn menu_target_class() -> Option<&'static AnyClass> {
        const CLASS_NAME: &CStr = c"GpuiBaseSpellcheckMenuTarget";
        REGISTER_MENU_TARGET.call_once(|| unsafe {
            if AnyClass::get(CLASS_NAME).is_some() {
                return;
            }
            let Some(super_cls) = AnyClass::get(c"NSObject") else {
                return;
            };
            let cls = ffi::objc_allocateClassPair(super_cls, CLASS_NAME.as_ptr(), 0);
            if cls.is_null() {
                return;
            }
            let imp: Imp = mem::transmute(
                menu_item_selected as unsafe extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject),
            );
            ffi::class_addMethod(cls, sel!(menuItemSelected:), imp, c"v@:@".as_ptr());
            ffi::objc_registerClassPair(cls);
        });
        AnyClass::get(CLASS_NAME)
    }

    unsafe extern "C-unwind" fn menu_item_selected(
        _this: &AnyObject,
        _: Sel,
        sender: *mut AnyObject,
    ) {
        if sender.is_null() {
            return;
        }
        let tag: isize = unsafe { msg_send![sender, tag] };
        SELECTED_MENU_TAG.with(|cell| cell.set(Some(tag)));
    }
}

#[cfg(target_os = "macos")]
pub use macos::set_text_content_type;
#[cfg(target_os = "macos")]
pub(crate) use macos::schedule_context_menu;

use gpui::SharedString;

/// Presentation-independent context-menu model produced by the editor.
#[derive(Default)]
pub struct NativeMenu {
    pub items: Vec<NativeMenuItem>,
}

pub enum NativeMenuItem {
    Separator,
    Action {
        label: SharedString,
        disabled: bool,
        action: Box<dyn gpui::Action>,
    },
}

impl NativeMenu {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn menu(self, label: impl Into<SharedString>, action: Box<dyn gpui::Action>) -> Self {
        self.menu_with_disabled(label, false, action)
    }

    pub fn menu_with_disabled(
        mut self,
        label: impl Into<SharedString>,
        disabled: bool,
        action: Box<dyn gpui::Action>,
    ) -> Self {
        self.items.push(NativeMenuItem::Action {
            label: label.into(),
            disabled,
            action,
        });
        self
    }

    pub fn separator(mut self) -> Self {
        self.items.push(NativeMenuItem::Separator);
        self
    }
}
