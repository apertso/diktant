//! UI Automation for the painted pages and popups. Elements come from the display list, so screen
//! readers see what is on screen. Text fields are native windows and describe themselves.
#![allow(non_upper_case_globals)] // UI Automation names its constants this way.
use super::*;
use crate::view::Op;
use windows::core::{implement, Error, IUnknown, Interface, Result, BSTR, PCWSTR};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER, SAFEARRAY};
use windows::Win32::System::Ole::{SafeArrayCreateVector, SafeArrayPutElement};
use windows::Win32::System::Variant::{VARIANT, VT_I4};
use windows::Win32::UI::Accessibility::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Node { Root, Act(Act), Text(usize), Choice(usize) }

struct Info { name: String, kind: UIA_CONTROLTYPE_ID, r: view::Rect, visible: bool, enabled: bool, on: Option<bool> }

/// What an icon-only button does, for screen readers and tooltips.
pub fn tip(act: Act) -> &'static str {
    match act {
        Act::Copy(_) => "Copy",
        Act::CopySuggestion(_) => "Copy suggested edit",
        Act::More(_) => "More actions",
        Act::Remove(_) => "Remove phrase",
        Act::RemoveKey(Key::Azure) => "Remove Azure resource and saved key",
        Act::RemoveKey(Key::Groq) => "Remove saved Groq key",
        _ => "",
    }
}

fn title(act: Act) -> &'static str {
    match act {
        Act::Minimize => "Minimize",
        Act::Maximize => "Maximize",
        Act::Close => "Hide in system tray",
        Act::Combo(Choice::Shortcut) => "Keyboard shortcut",
        Act::Combo(Choice::Device) => "Microphone",
        Act::Combo(Choice::Speech) => "Speech recognition",
        Act::Combo(Choice::Editor) => "Text cleanup",
        Act::Switch(Flag::Bar) => "Show floating bar",
        Act::Switch(Flag::Sounds) => "Dictation sounds",
        Act::Switch(Flag::Startup) => "Start with Windows",
        Act::Switch(Flag::Updates) => "Check for updates automatically",
        Act::GetKey(Key::Azure) => "Get Azure API key",
        Act::GetKey(Key::Groq) => "Get Groq API key",
        Act::SaveKey(Key::Azure) => "Save Azure resource and API key",
        Act::SaveKey(Key::Groq) => "Save Groq API key",
        _ => tip(act),
    }
}

impl App {
    fn nodes(&self) -> Vec<Node> {
        let mut out: Vec<Node> = self.v.frame.items.iter().enumerate().filter_map(|(i, item)| match &item.op {
            Op::Button { act, .. } | Op::Switch { act, .. } | Op::Combo { act, .. } => Some(Node::Act(*act)),
            Op::Text(..) => Some(Node::Text(i)),
            _ => None,
        }).collect();
        if let Some(p) = &self.v.popup { out.extend((0..p.entries.len()).filter(|&i| !p.entries[i].text.is_empty()).map(Node::Choice)); }
        out
    }

    fn node_info(&self, node: Node) -> Option<Info> {
        let (index, act) = match node {
            Node::Root => {
                let (w, h) = self.client();
                return Some(Info { name: store::APP.into(), kind: UIA_WindowControlTypeId, r: (0.0, 0.0, w, h), visible: true, enabled: true, on: None });
            }
            Node::Choice(i) => {
                // Popup rows, moved into window coordinates.
                let p = self.v.popup.as_ref()?;
                let (e, r) = (p.entries.get(i)?, *p.rows().get(i)?);
                let mut o = POINT { x: p.x, y: p.y };
                unsafe { ScreenToClient(self.main, &mut o); }
                let s = ui::scale();
                let kind = if p.menu { UIA_MenuItemControlTypeId } else { UIA_ListItemControlTypeId };
                return Some(Info { name: e.text.clone(), kind, r: (o.x as f32 / s + r.0, o.y as f32 / s + r.1, r.2, r.3), visible: true, enabled: true, on: None });
            }
            Node::Text(i) => (Some(i), None),
            Node::Act(a) => (None, Some(a)),
        };
        let items = &self.v.frame.items;
        let item = match index {
            Some(i) => items.get(i)?,
            None => items.iter().find(|i| matches!(&i.op, Op::Button { act: a, .. } | Op::Switch { act: a, .. } | Op::Combo { act: a, .. } if Some(*a) == act))?,
        };
        let (name, kind, r, enabled, on) = match &item.op {
            Op::Text(r, t, ..) => (t.clone(), UIA_TextControlTypeId, *r, true, None),
            Op::Button { act, r, text, enabled, .. } => {
                let name = title(*act);
                (if name.is_empty() { text.trim().to_string() } else { name.into() }, UIA_ButtonControlTypeId, *r, *enabled, None)
            }
            Op::Switch { act, r, on, enabled } => (title(*act).into(), UIA_CheckBoxControlTypeId, *r, *enabled, Some(*on)),
            Op::Combo { act, r, text, enabled } => (format!("{}: {text}", title(*act)), UIA_ComboBoxControlTypeId, *r, *enabled, None),
            _ => return None,
        };
        let visible = item.clip.is_none_or(|c| { let m = view::meet(r, c); m.2 > 0.0 && m.3 > 0.0 });
        Some(Info { name, kind, r, visible, enabled, on })
    }

    fn node_at(&self, x: f32, y: f32) -> Node {
        self.nodes().into_iter().rev().find(|n| self.node_info(*n).is_some_and(|i| i.visible && view::inside(i.r, x, y))).unwrap_or(Node::Root)
    }

    fn focused(&self) -> Option<Node> {
        if let Some(i) = self.v.popup.as_ref().and_then(|p| p.hover) { return Some(Node::Choice(i)); }
        self.v.st.focus.map(Node::Act)
    }

    /// Tells screen readers that painted focus moved.
    pub(super) fn announce_focus(&self) {
        if unsafe { !UiaClientsAreListening().as_bool() } { return; }
        if let Some(n) = self.focused() {
            let el: IRawElementProviderSimple = Element(self.main as usize, n).into();
            unsafe { let _ = UiaRaiseAutomationEvent(&el, UIA_AutomationFocusChangedEventId); }
        }
    }

    /// Carries out an action a screen reader asked for.
    pub(super) fn perform(&mut self, node: Node) -> Option<After> {
        match node {
            Node::Act(a) if self.v.frame.items.iter().any(|i| matches!(&i.op, Op::Button { act, enabled: true, .. } | Op::Switch { act, enabled: true, .. } | Op::Combo { act, enabled: true, .. } if *act == a)) => self.activate(a),
            Node::Choice(i) => {
                let owner = self.v.popup.as_ref().filter(|p| i < p.entries.len())?.owner;
                self.close_popup();
                self.choose(owner, i)
            }
            _ => None,
        }
    }
}

pub fn respond(hwnd: HWND, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let el: IRawElementProviderSimple = Element(hwnd as usize, Node::Root).into();
    unsafe { UiaReturnRawElementProvider(h(hwnd as usize), windows::Win32::Foundation::WPARAM(wp), windows::Win32::Foundation::LPARAM(lp), &el).0 }
}

/// Names a native text field after its painted label.
pub fn name_field(hwnd: HWND, name: &str) {
    unsafe {
        if let Ok(s) = CoCreateInstance::<_, IAccPropServices>(&CAccPropServices, None, CLSCTX_INPROC_SERVER) {
            let _ = s.SetHwndPropStr(h(hwnd as usize), OBJID_CLIENT as u32, 0, PROPID_ACC_NAME, PCWSTR(wide(name).as_ptr()));
        }
    }
}

fn h(hwnd: usize) -> windows::Win32::Foundation::HWND { windows::Win32::Foundation::HWND(hwnd as _) }
fn gone<T>() -> Result<T> { Err(Error::from_hresult(windows::core::HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32))) }

#[implement(IRawElementProviderSimple, IRawElementProviderFragment, IRawElementProviderFragmentRoot, IInvokeProvider, IToggleProvider)]
struct Element(usize, Node);

impl Element_Impl {
    fn info(&self) -> Result<Info> { with_app(|a| a.node_info(self.1)).flatten().map_or_else(gone, Ok) }
    fn at(&self, node: Node) -> IRawElementProviderFragment { Element(self.0, node).into() }
    fn act(&self) -> Result<()> {
        // Run it from the message loop, so a dialog or menu cannot hold up the caller.
        with_app(|a| a.v.asked = Some(self.1));
        unsafe { PostMessageW(self.0 as HWND, WM_ASKED, 0, 0); }
        Ok(())
    }
}

impl IRawElementProviderSimple_Impl for Element_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> { Ok(ProviderOptions_ServerSideProvider | ProviderOptions_UseComThreading) }
    fn GetPatternProvider(&self, id: UIA_PATTERN_ID) -> Result<IUnknown> {
        let i = self.info()?;
        let wanted = match id {
            UIA_TogglePatternId => i.on.is_some(),
            UIA_InvokePatternId => i.on.is_none() && !matches!(self.1, Node::Root | Node::Text(_)),
            _ => false,
        };
        if wanted { self.at(self.1).cast() } else { Err(Error::empty()) }
    }
    fn GetPropertyValue(&self, id: UIA_PROPERTY_ID) -> Result<VARIANT> {
        let i = self.info()?;
        Ok(match id {
            UIA_NamePropertyId => BSTR::from(i.name).into(),
            UIA_ControlTypePropertyId => i.kind.0.into(),
            UIA_IsEnabledPropertyId => i.enabled.into(),
            UIA_IsOffscreenPropertyId => (!i.visible).into(),
            UIA_IsKeyboardFocusablePropertyId => (i.enabled && matches!(self.1, Node::Act(_) | Node::Choice(_))).into(),
            UIA_HasKeyboardFocusPropertyId => (with_app(|a| a.focused()).flatten() == Some(self.1)).into(),
            _ => VARIANT::default(),
        })
    }
    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        if self.1 == Node::Root { unsafe { UiaHostProviderFromHwnd(h(self.0)) } } else { Err(Error::empty()) }
    }
}

impl IRawElementProviderFragment_Impl for Element_Impl {
    fn Navigate(&self, to: NavigateDirection) -> Result<IRawElementProviderFragment> {
        let nodes = with_app(|a| a.nodes()).unwrap_or_default();
        let me = nodes.iter().position(|n| *n == self.1);
        let next = match to {
            NavigateDirection_Parent if self.1 != Node::Root => Some(Node::Root),
            NavigateDirection_FirstChild if self.1 == Node::Root => nodes.first().copied(),
            NavigateDirection_LastChild if self.1 == Node::Root => nodes.last().copied(),
            NavigateDirection_NextSibling => me.and_then(|i| nodes.get(i + 1).copied()),
            NavigateDirection_PreviousSibling => me.and_then(|i| i.checked_sub(1)).map(|i| nodes[i]),
            _ => None,
        };
        next.map(|n| self.at(n)).ok_or_else(Error::empty)
    }
    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        let id = match self.1 {
            Node::Root => return Ok(std::ptr::null_mut()),
            Node::Text(i) => [1, i as i32],
            Node::Choice(i) => [2, i as i32],
            // Stable for as long as the control means the same thing.
            Node::Act(a) => [3, format!("{a:?}").bytes().fold(7i32, |n, b| n.wrapping_mul(31).wrapping_add(b as i32))],
        };
        unsafe {
            let a = SafeArrayCreateVector(VT_I4, 0, 3);
            for (i, v) in [UiaAppendRuntimeId as i32, id[0], id[1]].iter().enumerate() { SafeArrayPutElement(a, &(i as i32), v as *const i32 as _)?; }
            Ok(a)
        }
    }
    fn BoundingRectangle(&self) -> Result<UiaRect> {
        let r = self.info()?.r;
        let mut o = POINT { x: 0, y: 0 };
        unsafe { ClientToScreen(self.0 as HWND, &mut o); }
        let s = ui::scale();
        Ok(UiaRect { left: (o.x as f32 + r.0 * s) as f64, top: (o.y as f32 + r.1 * s) as f64, width: (r.2 * s) as f64, height: (r.3 * s) as f64 })
    }
    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> { Ok(std::ptr::null_mut()) }
    fn SetFocus(&self) -> Result<()> {
        if let Node::Act(act) = self.1 { with_app(|a| { a.v.st.focus = Some(act); unsafe { SetFocus(a.main); } ui::invalidate(a.main); }); }
        Ok(())
    }
    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> { self.at(Node::Root).cast() }
}

impl IRawElementProviderFragmentRoot_Impl for Element_Impl {
    fn ElementProviderFromPoint(&self, x: f64, y: f64) -> Result<IRawElementProviderFragment> {
        let mut p = POINT { x: x as i32, y: y as i32 };
        unsafe { ScreenToClient(self.0 as HWND, &mut p); }
        let s = ui::scale();
        Ok(self.at(with_app(|a| a.node_at(p.x as f32 / s, p.y as f32 / s)).unwrap_or(Node::Root)))
    }
    fn GetFocus(&self) -> Result<IRawElementProviderFragment> {
        with_app(|a| a.focused()).flatten().map(|n| self.at(n)).ok_or_else(Error::empty)
    }
}

impl IInvokeProvider_Impl for Element_Impl {
    fn Invoke(&self) -> Result<()> { self.act() }
}

impl IToggleProvider_Impl for Element_Impl {
    fn Toggle(&self) -> Result<()> { self.act() }
    fn ToggleState(&self) -> Result<ToggleState> { Ok(if self.info()?.on == Some(true) { ToggleState_On } else { ToggleState_Off }) }
}
