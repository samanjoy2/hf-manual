use std::{
    ffi::OsStr,
    os::windows::ffi::OsStrExt,
    path::Path,
    ptr,
    sync::mpsc::{self, Receiver},
};

use anyhow::Result;
use eframe::egui;
use windows::{
    Data::Xml::Dom::XmlDocument,
    UI::Notifications::{ToastNotification, ToastNotificationManager},
    Win32::{
        Storage::EnhancedStorage::{PKEY_AppUserModel_ID, PKEY_AppUserModel_ToastActivatorCLSID},
        System::{
            Com::{
                CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
                CoUninitialize, IPersistFile,
                StructuredStorage::{InitPropVariantFromCLSID, PROPVARIANT},
            },
            Variant::VT_LPWSTR,
            WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
        },
        UI::Shell::{
            IShellLinkW, PropertiesSystem::IPropertyStore, SHStrDupW,
            SetCurrentProcessExplicitAppUserModelID, ShellLink,
        },
    },
    core::{GUID, HSTRING, Interface, PCWSTR, w},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_OBJECT_0},
    System::Threading::{
        CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, INFINITE, OpenEventW, SetEvent,
        WaitForMultipleObjects,
    },
    UI::WindowsAndMessaging::{FindWindowW, SW_RESTORE, SetForegroundWindow, ShowWindow},
};

pub const NAME: &str = "HF Access Desk";
const APP_ID: &str = "com.samanjoy.hfaccessdesk";

#[derive(Clone, Copy)]
pub enum Destination {
    Pending,
    Settings,
}

impl Destination {
    pub fn parse(argument: &OsStr) -> Option<Self> {
        match argument.to_str()? {
            "hf-access-desk:pending" => Some(Self::Pending),
            "hf-access-desk:settings" => Some(Self::Settings),
            _ => None,
        }
    }

    fn uri(self) -> &'static str {
        match self {
            Self::Pending => "hf-access-desk:pending",
            Self::Settings => "hf-access-desk:settings",
        }
    }

    fn event(self) -> PCWSTR {
        match self {
            Self::Pending => w!("Local\\com.samanjoy.hfaccessdesk.pending"),
            Self::Settings => w!("Local\\com.samanjoy.hfaccessdesk.settings"),
        }
    }
}

pub struct Instance(HANDLE);
impl Drop for Instance {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

pub fn single_instance(destination: Option<Destination>) -> Result<Option<Instance>> {
    unsafe {
        let name = w!("Local\\com.samanjoy.hfaccessdesk.rust");
        let handle = CreateMutexW(ptr::null(), 0, name.as_ptr());
        if handle.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        let previous = GetLastError() == ERROR_ALREADY_EXISTS;
        let instance = Instance(handle);
        if previous {
            if let Some(destination) = destination {
                let event = OpenEventW(EVENT_MODIFY_STATE, 0, destination.event().as_ptr());
                if !event.is_null() {
                    SetEvent(event);
                    CloseHandle(event);
                }
            }
            let window = FindWindowW(ptr::null(), w!("HF Access Desk").as_ptr());
            if !window.is_null() {
                ShowWindow(window, SW_RESTORE);
                SetForegroundWindow(window);
            }
            return Ok(None);
        }
        SetCurrentProcessExplicitAppUserModelID(w!("com.samanjoy.hfaccessdesk"))?;
        Ok(Some(instance))
    }
}

pub fn installed() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|path| {
            path.parent().map(|parent| {
                parent.join("Uninstall HF Access Desk.exe").is_file()
                    && path
                        .file_name()
                        .is_some_and(|name| name == "HF Access Desk.exe")
            })
        })
        .unwrap_or(false)
}

pub fn listen_for_activation(
    ctx: egui::Context,
    initial: Option<Destination>,
) -> Receiver<Destination> {
    let (sender, receiver) = mpsc::channel();
    if let Some(destination) = initial {
        let _ = sender.send(destination);
    }
    std::thread::spawn(move || {
        let destinations = [Destination::Pending, Destination::Settings];
        // Auto-reset events let a second instance route a toast without opening a second window.
        let handles = destinations.map(|destination| unsafe {
            CreateEventW(ptr::null(), 0, 0, destination.event().as_ptr())
        });
        if handles.iter().all(|handle| !handle.is_null()) {
            loop {
                let outcome = unsafe {
                    WaitForMultipleObjects(handles.len() as u32, handles.as_ptr(), 0, INFINITE)
                };
                let index = outcome.wrapping_sub(WAIT_OBJECT_0) as usize;
                let Some(destination) = destinations.get(index) else {
                    break;
                };
                if sender.send(*destination).is_err() {
                    break;
                }
                ctx.request_repaint();
            }
        }
        for handle in handles.into_iter().filter(|handle| !handle.is_null()) {
            unsafe {
                CloseHandle(handle);
            }
        }
    });
    receiver
}

pub fn notify(title: &str, body: &str, destination: Destination) -> bool {
    let initialized = unsafe { RoInitialize(RO_INIT_MULTITHREADED).is_ok() };
    let result = (|| -> windows::core::Result<()> {
        let content = XmlDocument::new()?;
        let xml = format!(
            "<toast activationType=\"protocol\" launch=\"{}\"><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text></binding></visual></toast>",
            destination.uri(),
            xml_text(title),
            xml_text(body),
        );
        content.LoadXml(&HSTRING::from(xml))?;
        let toast = ToastNotification::CreateToastNotification(&content)?;
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP_ID))?.Show(&toast)
    })();
    if initialized {
        unsafe {
            RoUninitialize();
        }
    }
    result.is_ok()
}

fn xml_text(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

pub fn create_shortcut(path: &Path) -> Result<()> {
    let exe = std::env::current_exe()?;
    let exe_path = wide(exe.as_os_str());
    let shortcut_path = wide(path.as_os_str());
    let working = wide(exe.parent().unwrap().as_os_str());
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let result = (|| -> Result<()> {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.SetPath(PCWSTR(exe_path.as_ptr()))?;
            link.SetWorkingDirectory(PCWSTR(working.as_ptr()))?;
            link.SetDescription(w!("HF Access Desk"))?;
            let props: IPropertyStore = link.cast()?;

            let mut value = PROPVARIANT::default();
            // SHStrDupW allocates the string with the allocator used by PROPVARIANT.
            let field = &mut *value.Anonymous.Anonymous;
            field.vt = VT_LPWSTR;
            field.Anonymous.pwszVal = SHStrDupW(w!("com.samanjoy.hfaccessdesk"))?;
            props.SetValue(&PKEY_AppUserModel_ID, &value)?;
            // A stub activator preserves protocol toasts in Windows Action Center.
            let clsid = GUID::from_u128(0xad00c09f_73ce_4713_befb_3691e441c30c);
            let activator = InitPropVariantFromCLSID(&clsid)?;
            props.SetValue(&PKEY_AppUserModel_ToastActivatorCLSID, &activator)?;
            props.Commit()?;
            let file: IPersistFile = link.cast()?;
            file.Save(PCWSTR(shortcut_path.as_ptr()), true)?;
            Ok(())
        })();
        CoUninitialize();
        result
    }
}

fn wide(value: &OsStr) -> Vec<u16> {
    value.encode_wide().chain([0]).collect()
}

pub fn launch_installer(path: &Path) -> Result<()> {
    use windows::Win32::UI::Shell::{SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW};

    let installer = wide(path.as_os_str());
    let directory = wide(path.parent().unwrap().as_os_str());
    let mut launch = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC,
        lpVerb: w!("open"),
        lpFile: PCWSTR(installer.as_ptr()),
        lpDirectory: PCWSTR(directory.as_ptr()),
        nShow: SW_RESTORE,
        ..Default::default()
    };
    unsafe {
        ShellExecuteExW(&mut launch)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_and_replaces_the_start_menu_shortcut() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let shortcut = directory.path().join("HF Access Desk.lnk");
        create_shortcut(&shortcut)?;
        create_shortcut(&shortcut)?;
        assert!(std::fs::metadata(shortcut)?.len() > 0);
        Ok(())
    }
}
