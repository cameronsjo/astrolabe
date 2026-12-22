#[cfg(target_os = "macos")]
mod macos {
    use std::{
        cell::{Cell, RefCell},
        collections::HashMap,
        mem, ptr,
        sync::Once,
    };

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

    // FORK(spellcheck): minimal native macOS NSMenu presenter for input context
    // menus when no custom `on_context_menu` handler is registered.
    pub(crate) fn show_context_menu(
        window: &Window,
        position: Point<Pixels>,
        menu: NativeMenu,
    ) -> Option<Box<dyn Action>> {
        if menu.items.is_empty() || !is_main_thread() {
            return None;
        }
        let view = ns_view(window)?;
        let target_cls = menu_target_class()?;
        let menu_cls = AnyClass::get(c"NSMenu")?;
        let menu_item_cls = AnyClass::get(c"NSMenuItem")?;

        let selected_tag = autoreleasepool(|_| {
            let ns_menu: *mut AnyObject = unsafe { msg_send![menu_cls, alloc] };
            let empty = NSString::from_str("");
            let ns_menu: *mut AnyObject = unsafe { msg_send![ns_menu, initWithTitle: &*empty] };
            let ns_menu = unsafe { Retained::from_raw(ns_menu) }?;
            unsafe {
                let _: () = msg_send![&*ns_menu, setAutoenablesItems: false];
            }

            let target: *mut AnyObject = unsafe { msg_send![target_cls, alloc] };
            let target: *mut AnyObject = unsafe { msg_send![target, init] };
            let target = unsafe { Retained::from_raw(target) }?;
            let target_ptr = Retained::as_ptr(&target).cast_mut();

            for (index, item) in menu.items.iter().enumerate() {
                match item {
                    NativeMenuItem::Separator => {
                        let sep: *mut AnyObject = unsafe { msg_send![menu_item_cls, separatorItem] };
                        if !sep.is_null() {
                            unsafe {
                                let _: () = msg_send![&*ns_menu, addItem: sep];
                            }
                        }
                    }
                    NativeMenuItem::Action {
                        label, disabled, ..
                    } => {
                        let title = NSString::from_str(label.as_ref());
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
                    }
                }
            }

            let is_flipped: bool = unsafe { msg_send![view, isFlipped] };
            let y = if is_flipped {
                f32::from(position.y) as f64
            } else {
                let bounds: NSRect = unsafe { msg_send![view, bounds] };
                bounds.size.height - f32::from(position.y) as f64
            };
            let location = NSPoint::new(f32::from(position.x) as f64, y);

            SELECTED_MENU_TAG.with(|cell| cell.set(None));
            let _: bool = unsafe {
                msg_send![
                    &*ns_menu,
                    popUpMenuPositioningItem: ptr::null::<AnyObject>(),
                    atLocation: location,
                    inView: view,
                ]
            };
            SELECTED_MENU_TAG.with(|cell| cell.take())
        })?;

        let index = usize::try_from(selected_tag).ok()?;
        match menu.items.into_iter().nth(index)? {
            NativeMenuItem::Action { action, .. } => Some(action),
            NativeMenuItem::Separator => None,
        }
    }

    fn is_main_thread() -> bool {
        let Some(cls) = AnyClass::get(c"NSThread") else {
            return false;
        };
        unsafe { msg_send![cls, isMainThread] }
    }

    fn menu_target_class() -> Option<&'static AnyClass> {
        const CLASS_NAME: &std::ffi::CStr = c"GpuiBaseSpellcheckMenuTarget";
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
pub(crate) use macos::show_context_menu;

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
