use crate::team_hq::pack;
use objc2::{
    MainThreadMarker, MainThreadOnly, Message, define_class, msg_send, rc::Retained,
    runtime::ProtocolObject,
};
use objc2_foundation::{NSArray, NSObject, NSObjectProtocol, NSURL};
use objc2_ui_kit::{UIDocumentPickerDelegate, UIDocumentPickerViewController};
use objc2_uniform_type_identifiers::{UTType, UTTypeData, UTTypeFolder};
use std::{
    cell::RefCell,
    fs,
    io::{BufReader, Read},
    path::{Path, PathBuf},
};

static BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

thread_local! {
    static SCOPED: RefCell<Option<Retained<NSURL>>> = const { RefCell::new(None) };
    static DELEGATE: RefCell<Option<Retained<RobotPickerDelegate>>> = const { RefCell::new(None) };
    static GAME: RefCell<PathBuf> = RefCell::new(PathBuf::new());
}

pub fn pick(game: PathBuf) -> Result<(), String> {
    if BUSY.load(std::sync::atomic::Ordering::Acquire) {
        return Err("Still adding the last robot you picked.".into());
    }
    let Some(mtm) = MainThreadMarker::new() else {
        return Ok(());
    };
    GAME.with_borrow_mut(|g| *g = game);
    let types: [&UTType; 2] = unsafe { [UTTypeFolder, UTTypeData] };
    let picker = UIDocumentPickerViewController::initForOpeningContentTypes_asCopy(
        UIDocumentPickerViewController::alloc(mtm),
        &NSArray::from_slice(&types),
        false,
    );
    picker.setAllowsMultipleSelection(false);
    let delegate = DELEGATE.with_borrow_mut(|d| {
        d.get_or_insert_with(|| RobotPickerDelegate::new(mtm))
            .clone()
    });
    picker.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    let Some(window) = super::setup::key_window(mtm) else {
        return Ok(());
    };
    let Some(mut host) = window.rootViewController() else {
        return Ok(());
    };
    while let Some(next) = host.presentedViewController() {
        host = next;
    }
    host.presentViewController_animated_completion(&picker, true, None);
    Ok(())
}

pub fn release() {
    if let Some(url) = SCOPED.with_borrow_mut(Option::take) {
        unsafe { url.stopAccessingSecurityScopedResource() };
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RA2RobotFilesPickerDelegate"]
    struct RobotPickerDelegate;

    unsafe impl NSObjectProtocol for RobotPickerDelegate {}

    unsafe impl UIDocumentPickerDelegate for RobotPickerDelegate {
        #[unsafe(method(documentPicker:didPickDocumentsAtURLs:))]
        fn did_pick(&self, _picker: &UIDocumentPickerViewController, urls: &NSArray<NSURL>) {
            if let Some(url) = urls.firstObject() {
                start(&url);
            }
        }
    }
);

impl RobotPickerDelegate {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        unsafe { msg_send![super(this), init] }
    }
}

fn start(url: &NSURL) {
    let Some(path) = url.path().map(|p| p.to_string()) else {
        return;
    };
    let game = GAME.with_borrow(Clone::clone);
    if BUSY.swap(true, std::sync::atomic::Ordering::AcqRel) {
        return;
    }
    if unsafe { url.startAccessingSecurityScopedResource() } {
        SCOPED.with_borrow_mut(|s| *s = Some(url.retain()));
    }
    std::thread::spawn(move || {
        let result = install(Path::new(&path), &game);
        BUSY.store(false, std::sync::atomic::Ordering::Release);
        pack::deliver(result);
    });
}

fn install(source: &Path, game: &Path) -> Result<pack::Installed, String> {
    let staging = game.parent().unwrap_or(game).join(".robot-import");
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
    let result = unpack_and_install(source, game, &staging);
    let _ = fs::remove_dir_all(&staging);
    result
}

fn unpack_and_install(
    source: &Path,
    game: &Path,
    staging: &Path,
) -> Result<pack::Installed, String> {
    let picked = staging.join("picked");
    super::setup::copy_coordinated(source, &picked)?;
    let mut magic = [0u8; 4];
    let is_zip = fs::File::open(&picked)
        .and_then(|mut f| f.read_exact(&mut magic))
        .is_ok()
        && magic == *b"PK\x03\x04";
    if !is_zip {
        let robot = staging.join("picked.bot");
        fs::rename(&picked, &robot).map_err(|e| e.to_string())?;
        return pack::install(&robot, game);
    }
    let unpacked = staging.join("files");
    let file = fs::File::open(&picked).map_err(|e| e.to_string())?;
    crate::unzip::unpack(BufReader::with_capacity(1 << 20, file), &unpacked)
        .map_err(|_| "That ZIP file can't be read.".to_string())?;
    pack::install(&unpacked, game)
}
