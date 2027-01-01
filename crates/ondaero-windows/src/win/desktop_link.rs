//! The shortcut on the desktop: opens Tasks, whether Ondaero runs already or not.

use std::path::{Path, PathBuf};

use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree, IPersistFile,
};
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, IShellLinkW, KF_FLAG_DEFAULT, SHGetKnownFolderPath, ShellLink,
};
use windows::core::{HSTRING, Interface, Result};

/// Where it is: the desktop as Windows has it now, which may be in OneDrive.
fn place() -> Option<PathBuf> {
    unsafe {
        let name = SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None).ok()?;
        let desktop = name.to_string();
        CoTaskMemFree(Some(name.0 as *const _));
        Some(PathBuf::from(desktop.ok()?).join("Ondaero.lnk"))
    }
}

pub fn there() -> bool {
    place().is_some_and(|link| link.exists())
}

/// Puts it there or takes it away; whether that went through.
pub fn set(on: bool) -> bool {
    let Some(link) = place() else {
        return false;
    };
    if on {
        std::env::current_exe().is_ok_and(|program| write(&program, &link).is_ok())
    } else {
        std::fs::remove_file(&link).is_ok() || !link.exists()
    }
}

fn write(program: &Path, link: &Path) -> Result<()> {
    unsafe {
        let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        shell.SetPath(&HSTRING::from(program.as_os_str()))?;
        shell.SetArguments(&HSTRING::from(super::TASKS_ARGUMENT))?;
        if let Some(folder) = program.parent() {
            shell.SetWorkingDirectory(&HSTRING::from(folder.as_os_str()))?;
        }
        let file: IPersistFile = shell.cast()?;
        file.Save(&HSTRING::from(link.as_os_str()), true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::{
        COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize, STGM_READ,
    };

    #[test]
    fn a_shortcut_starts_this_program_with_tasks() {
        let link = std::env::temp_dir().join(format!("ondaero-ярлык-{}.lnk", std::process::id()));
        let program = std::env::current_exe().unwrap();
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).unwrap();
            write(&program, &link).unwrap();
            {
                let shell: IShellLinkW =
                    CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
                let file: IPersistFile = shell.cast().unwrap();
                file.Load(&HSTRING::from(link.as_os_str()), STGM_READ)
                    .unwrap();
                let mut arguments = [0u16; 64];
                shell.GetArguments(&mut arguments).unwrap();
                let end = arguments.iter().position(|c| *c == 0).unwrap();
                assert_eq!(String::from_utf16_lossy(&arguments[..end]), "--tasks");
            }
            CoUninitialize();
        }
        std::fs::remove_file(&link).unwrap();
    }
}
