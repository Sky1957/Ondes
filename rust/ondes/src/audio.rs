//! Petits outils Core Audio (énumération des sorties, identifiants).

use windows::Win32::Media::Audio::{DEVICE_STATE_ACTIVE, EDataFlow, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};
use windows::core::{PWSTR, Result};

pub fn enumerator() -> Result<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

/// Chaîne allouée par COM → String (et libération).
pub fn take(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    let s = unsafe { p.to_string() }.unwrap_or_default();
    unsafe { CoTaskMemFree(Some(p.0 as _)) };
    s
}

pub fn id(d: &IMMDevice) -> Option<String> {
    unsafe { d.GetId() }.ok().map(take)
}

/// Appareils actifs d'un sens (sorties : eRender, entrées : eCapture).
pub fn active(e: &IMMDeviceEnumerator, flow: EDataFlow) -> Vec<IMMDevice> {
    let mut out = Vec::new();
    if let Ok(c) = unsafe { e.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE) } {
        for i in 0..unsafe { c.GetCount() }.unwrap_or(0) {
            if let Ok(d) = unsafe { c.Item(i) } {
                out.push(d);
            }
        }
    }
    out
}
