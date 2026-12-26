//! Where people look for it: the Start menu, and Explorer's "Send to" menu for files.

use std::path::{Path, PathBuf};

use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
use windows::core::{HSTRING, Interface, Result, w};

use crate::host;

pub struct Places {
    links: Vec<PathBuf>,
}

impl Places {
    /// `made` is a file that says it was done before. So whoever takes them away doesn't get them back.
    pub fn open(folders: Vec<PathBuf>, made: &Path) -> Self {
        let places = Self { links: folders.into_iter().map(|folder| folder.join("Phone Drop.lnk")).collect() };
        if !made.exists() {
            if places.set(true).is_ok() {
                let _ = std::fs::write(made, "");
            }
        } else {
            // They keep working after the program was moved to another folder.
            let _ = places.links.iter().filter(|link| link.exists()).try_for_each(|link| make(link));
        }
        places
    }

    pub fn is_on(&self) -> bool {
        self.links.iter().any(|link| link.exists())
    }

    pub fn set(&self, on: bool) -> Result<()> {
        for link in &self.links {
            if on {
                make(link)?;
            } else if link.exists() {
                std::fs::remove_file(link)?;
            }
        }
        Ok(())
    }
}

fn make(link: &Path) -> Result<()> {
    host::prepare_thread();
    unsafe {
        let shortcut: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        shortcut.SetPath(&HSTRING::from(std::env::current_exe()?.as_os_str()))?;
        shortcut.SetDescription(w!("Text, photos and files between this computer and your phone"))?;
        shortcut.cast::<IPersistFile>()?.Save(&HSTRING::from(link.as_os_str()), true)
    }
}
