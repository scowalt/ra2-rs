use super::validate_game;
use objc2_app_kit::{NSApplication, NSModalResponseCancel, NSModalResponseOK, NSOpenPanel};
use objc2_foundation::{
    MainThreadMarker, NSString, NSURL, NSURLBookmarkCreationOptions,
    NSURLBookmarkResolutionOptions, NSUserDefaults,
};
use std::path::PathBuf;

fn remember(url: &NSURL, defaults: &NSUserDefaults, key: &NSString) {
    match url.bookmarkDataWithOptions_includingResourceValuesForKeys_relativeToURL_error(
        NSURLBookmarkCreationOptions::WithSecurityScope,
        None,
        None,
    ) {
        Ok(data) => {
            // SAFETY: NSData is a property-list value accepted by NSUserDefaults.
            unsafe { defaults.setObject_forKey(Some(&data), key) };
        }
        Err(error) => eprintln!("Cannot remember the game folder: {error}"),
    }
}

fn remembered_folder(defaults: &NSUserDefaults, key: &NSString) -> Option<PathBuf> {
    let bookmark = defaults.dataForKey(key)?;
    // SAFETY: The stale flag is optional. Refresh the bookmark after validation.
    let url = unsafe {
        NSURL::URLByResolvingBookmarkData_options_relativeToURL_bookmarkDataIsStale_error(
            &bookmark,
            NSURLBookmarkResolutionOptions::WithSecurityScope
                | NSURLBookmarkResolutionOptions::WithoutUI
                | NSURLBookmarkResolutionOptions::WithoutMounting,
            None,
            std::ptr::null_mut(),
        )
    }
    .ok()?;
    let path = url.to_file_path()?;
    // SAFETY: This URL came from an app-scoped bookmark. The game needs the
    // selected folder for the lifetime of the process, including saves on exit.
    if !unsafe { url.startAccessingSecurityScopedResource() } {
        return None;
    }
    if let Ok(game) = validate_game(&path) {
        remember(&url, defaults, key);
        return Some(game);
    }
    // SAFETY: Balance the successful start for a folder we won't use.
    unsafe { url.stopAccessingSecurityScopedResource() };
    None
}

pub(super) fn choose_game_folder() -> Result<PathBuf, String> {
    let defaults = NSUserDefaults::standardUserDefaults();
    let key = NSString::from_str("GameFolderBookmark");
    if let Some(game) = remembered_folder(&defaults, &key) {
        return Ok(game);
    }
    let main = MainThreadMarker::new().ok_or("Choose the game folder on the main thread")?;
    NSApplication::sharedApplication(main);
    let panel = NSOpenPanel::openPanel(main);
    panel.setCanChooseDirectories(true);
    panel.setCanChooseFiles(false);
    panel.setPrompt(Some(&NSString::from_str("Use Game Folder")));
    panel.setMessage(Some(&NSString::from_str(
        "Choose your Robot Arena 2 folder containing RA2.cfz and Components.cfz.",
    )));
    loop {
        let response = panel.runModal();
        if response == NSModalResponseCancel {
            std::process::exit(0);
        }
        if response != NSModalResponseOK {
            return Err("Could not open the game folder chooser".into());
        }
        if let Some(url) = panel.URL()
            && let Some(path) = url.to_file_path()
            && let Ok(game) = validate_game(&path)
        {
            remember(&url, &defaults, &key);
            return Ok(game);
        }
        panel.setMessage(Some(&NSString::from_str(
            "That folder is missing game files. Choose the folder containing RA2.cfz, Components.cfz, UI, Components and Arenas.",
        )));
    }
}
