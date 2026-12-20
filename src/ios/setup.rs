//! Native first-run screen: one button that opens the iPad file picker for the game folder
//! or a ZIP of it, then a progress bar while the files are copied in.
use objc2::{
    MainThreadMarker, MainThreadOnly, define_class, msg_send, rc::Retained, runtime::ProtocolObject,
};
use objc2_foundation::{
    NSArray, NSError, NSFileCoordinator, NSFileCoordinatorReadingOptions, NSObject,
    NSObjectProtocol, NSString, NSURL,
};
use objc2_ui_kit::{
    NSLayoutConstraint, NSTextAlignment, UIAction, UIApplication, UIButton, UIButtonConfiguration,
    UIButtonConfigurationCornerStyle, UIButtonConfigurationSize, UIColor, UIDocumentPickerDelegate,
    UIDocumentPickerViewController, UIFont, UIFontWeightBold, UIImage, UIImageView, UILabel,
    UILayoutConstraintAxis, UIProgressView, UIStackView, UIStackViewAlignment, UIView,
    UIViewAutoresizing, UIWindow, UIWindowScene,
};
use objc2_uniform_type_identifiers::{UTType, UTTypeFolder, UTTypeZIP};
use std::{
    cell::RefCell,
    fs,
    io::BufReader,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

static READY: AtomicBool = AtomicBool::new(false);

pub fn ready() -> bool {
    READY.load(Ordering::Acquire)
}

pub fn mark_ready() {
    READY.store(true, Ordering::Release);
}

#[derive(Clone, Debug, PartialEq)]
enum Phase {
    /// Nothing picked yet.
    Waiting,
    /// Waiting for the file provider (iCloud, OneDrive) to hand the files over.
    Preparing,
    Copying(f32),
    Failed(String),
    Done,
}

struct Shared {
    documents: PathBuf,
    target: PathBuf,
    phase: Phase,
}

static SHARED: Mutex<Option<Shared>> = Mutex::new(None);

fn set_phase(phase: Phase) {
    if let Ok(mut s) = SHARED.lock()
        && let Some(s) = s.as_mut()
    {
        s.phase = phase;
    }
}

fn phase() -> Phase {
    SHARED
        .lock()
        .ok()
        .and_then(|s| s.as_ref().map(|s| s.phase.clone()))
        .unwrap_or(Phase::Waiting)
}

/// Called before the app starts when no game folder was found.
pub fn wait_for_files(documents: PathBuf, target: PathBuf) {
    if let Ok(mut s) = SHARED.lock() {
        *s = Some(Shared {
            documents,
            target,
            phase: Phase::Waiting,
        });
    }
}

struct Screen {
    root: Retained<UIView>,
    button: Retained<UIButton>,
    status: Retained<UILabel>,
    progress: Retained<UIProgressView>,
    delegate: Retained<PickerDelegate>,
    shown: Phase,
}

thread_local! {
    static SCREEN: RefCell<Option<Screen>> = const { RefCell::new(None) };
}

/// Runs every frame on the main thread while the game waits for its files.
pub fn tick() {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    SCREEN.with_borrow_mut(|screen| {
        if screen.is_none() {
            let Some(window) = key_window(mtm) else {
                return;
            };
            *screen = Some(build(mtm, &window));
            import_dropped_zip();
        }
        let Some(s) = screen.as_mut() else { return };
        let now = phase();
        if now == s.shown {
            return;
        }
        match &now {
            Phase::Waiting => {}
            Phase::Preparing => {
                s.button.setEnabled(false);
                s.status.setHidden(false);
                s.status
                    .setText(Some(&NSString::from_str("Getting your files ready…")));
                s.progress.setHidden(false);
                s.progress.setProgress_animated(0.0, false);
            }
            Phase::Copying(f) => {
                s.button.setEnabled(false);
                s.status.setHidden(false);
                s.status.setText(Some(&NSString::from_str(&format!(
                    "Copying game files · {:.0}%",
                    f * 100.0
                ))));
                s.progress.setHidden(false);
                s.progress.setProgress_animated(*f, true);
            }
            Phase::Failed(message) => {
                s.button.setEnabled(true);
                s.progress.setHidden(true);
                s.status.setHidden(false);
                s.status.setText(Some(&NSString::from_str(message)));
            }
            Phase::Done => {
                s.root.removeFromSuperview();
                *screen = None;
                mark_ready();
                return;
            }
        }
        s.shown = now;
    });
}

pub(super) fn key_window(mtm: MainThreadMarker) -> Option<Retained<UIWindow>> {
    let app = UIApplication::sharedApplication(mtm);
    let scenes = app.connectedScenes();
    for scene in scenes.iter() {
        if let Ok(scene) = scene.downcast::<UIWindowScene>() {
            let windows = scene.windows();
            if let Some(w) = windows
                .iter()
                .find(|w| w.isKeyWindow())
                .or(windows.firstObject())
            {
                return Some(w);
            }
        }
    }
    None
}

fn label(mtm: MainThreadMarker, text: &str, font: &UIFont, color: &UIColor) -> Retained<UILabel> {
    let l = UILabel::new(mtm);
    l.setText(Some(&NSString::from_str(text)));
    unsafe {
        l.setFont(Some(font));
        l.setTextColor(Some(color));
    }
    l.setTextAlignment(NSTextAlignment::Center);
    l.setNumberOfLines(0);
    l
}

fn build(mtm: MainThreadMarker, window: &UIWindow) -> Screen {
    let root = UIView::new(mtm);
    root.setFrame(window.bounds());
    root.setAutoresizingMask(
        UIViewAutoresizing::FlexibleWidth | UIViewAutoresizing::FlexibleHeight,
    );
    root.setBackgroundColor(Some(&UIColor::colorWithRed_green_blue_alpha(
        0.045, 0.065, 0.10, 1.0,
    )));

    let white = UIColor::whiteColor();
    let dim = UIColor::colorWithRed_green_blue_alpha(0.62, 0.69, 0.78, 1.0);

    let icon = UIImageView::new(mtm);
    if let Some(image) = UIImage::systemImageNamed(&NSString::from_str("gearshape.2.fill")) {
        icon.setImage(Some(&image));
    }
    let tint = UIColor::colorWithRed_green_blue_alpha(0.37, 0.78, 1.0, 1.0);
    unsafe { icon.setTintColor(Some(&tint)) };
    icon.setContentMode(objc2_ui_kit::UIViewContentMode::ScaleAspectFit);

    let title = label(
        mtm,
        "Robot Arena 2 files needed",
        &UIFont::systemFontOfSize_weight(30.0, unsafe { UIFontWeightBold }),
        &white,
    );
    let subtitle = label(
        mtm,
        "Pick your Robot Arena 2 folder or a ZIP of it.",
        &UIFont::systemFontOfSize(18.0),
        &dim,
    );

    let config = UIButtonConfiguration::filledButtonConfiguration(mtm);
    config.setTitle(Some(&NSString::from_str("Choose game files…")));
    config.setImage(UIImage::systemImageNamed(&NSString::from_str("folder.fill")).as_deref());
    config.setImagePadding(10.0);
    config.setButtonSize(UIButtonConfigurationSize::Large);
    config.setCornerStyle(UIButtonConfigurationCornerStyle::Large);
    let handler = block2::RcBlock::new(|_: std::ptr::NonNull<UIAction>| {
        if let Some(mtm) = MainThreadMarker::new() {
            present_picker(mtm);
        }
    });
    // UIKit copies the handler block; ours stays alive for the duration of the call.
    let action = unsafe { UIAction::actionWithHandler(block2::RcBlock::as_ptr(&handler), mtm) };
    let button = UIButton::buttonWithConfiguration_primaryAction(&config, Some(&action));

    let status = label(mtm, "", &UIFont::systemFontOfSize(15.0), &dim);
    status.setHidden(true);
    let progress = UIProgressView::new(mtm);
    progress.setHidden(true);

    let stack = UIStackView::new(mtm);
    stack.setAxis(UILayoutConstraintAxis::Vertical);
    stack.setAlignment(UIStackViewAlignment::Center);
    stack.setSpacing(14.0);
    for (view, after) in [
        (Retained::into_super(icon.clone()), 18.0),
        (Retained::into_super(title), 8.0),
        (Retained::into_super(subtitle), 28.0),
        (
            Retained::into_super(Retained::into_super(button.clone())),
            22.0,
        ),
        (Retained::into_super(status.clone()), 10.0),
        (Retained::into_super(progress.clone()), 0.0),
    ] {
        stack.addArrangedSubview(&view);
        stack.setCustomSpacing_afterView(after, &view);
    }
    stack.setTranslatesAutoresizingMaskIntoConstraints(false);
    root.addSubview(&stack);
    let constraints = [
        stack
            .centerXAnchor()
            .constraintEqualToAnchor(&root.centerXAnchor()),
        stack
            .centerYAnchor()
            .constraintEqualToAnchor(&root.centerYAnchor()),
        stack
            .widthAnchor()
            .constraintLessThanOrEqualToConstant(560.0),
        stack
            .widthAnchor()
            .constraintLessThanOrEqualToAnchor_multiplier(&root.widthAnchor(), 0.84),
        icon.widthAnchor().constraintEqualToConstant(64.0),
        icon.heightAnchor().constraintEqualToConstant(64.0),
        progress.widthAnchor().constraintEqualToConstant(320.0),
    ];
    NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&constraints), mtm);
    window.addSubview(&root);

    let delegate = PickerDelegate::new(mtm);
    Screen {
        root,
        button,
        status,
        progress,
        delegate,
        shown: Phase::Waiting,
    }
}

fn present_picker(mtm: MainThreadMarker) {
    let types: [&UTType; 2] = unsafe { [UTTypeFolder, UTTypeZIP] };
    let picker = UIDocumentPickerViewController::initForOpeningContentTypes_asCopy(
        UIDocumentPickerViewController::alloc(mtm),
        &NSArray::from_slice(&types),
        false,
    );
    picker.setAllowsMultipleSelection(false);
    SCREEN.with_borrow(|s| {
        if let Some(s) = s {
            picker.setDelegate(Some(ProtocolObject::from_ref(&*s.delegate)));
        }
    });
    let Some(window) = key_window(mtm) else {
        return;
    };
    let Some(mut host) = window.rootViewController() else {
        return;
    };
    while let Some(next) = host.presentedViewController() {
        host = next;
    }
    host.presentViewController_animated_completion(&picker, true, None);
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RA2GameFilesPickerDelegate"]
    struct PickerDelegate;

    unsafe impl NSObjectProtocol for PickerDelegate {}

    unsafe impl UIDocumentPickerDelegate for PickerDelegate {
        #[unsafe(method(documentPicker:didPickDocumentsAtURLs:))]
        fn did_pick(&self, _picker: &UIDocumentPickerViewController, urls: &NSArray<NSURL>) {
            if let Some(url) = urls.firstObject() {
                start_import(&url);
            }
        }
    }
);

impl PickerDelegate {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        unsafe { msg_send![super(this), init] }
    }
}

/// A ZIP copied into the app's folder with the Files app starts importing on its own.
fn import_dropped_zip() {
    let Some(documents) = SHARED
        .lock()
        .ok()
        .and_then(|s| s.as_ref().map(|s| s.documents.clone()))
    else {
        return;
    };
    let mut zips: Vec<_> = fs::read_dir(&documents)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("zip")))
        .collect();
    zips.sort();
    if let Some(zip) = zips.first() {
        start_import(&NSURL::fileURLWithPath(&NSString::from_str(
            &zip.to_string_lossy(),
        )));
    }
}

fn start_import(url: &NSURL) {
    let Some(path) = url.path().map(|p| p.to_string()) else {
        return;
    };
    let Some((documents, target)) = SHARED
        .lock()
        .ok()
        .and_then(|s| s.as_ref().map(|s| (s.documents.clone(), s.target.clone())))
    else {
        return;
    };
    set_phase(Phase::Preparing);
    // Released by the import thread once the files are copied.
    let scoped = unsafe { url.startAccessingSecurityScopedResource() };
    std::thread::spawn(move || {
        let result = import(Path::new(&path), &documents, &target);
        if scoped {
            unsafe {
                NSURL::fileURLWithPath(&NSString::from_str(&path))
                    .stopAccessingSecurityScopedResource()
            };
        }
        set_phase(match result {
            Ok(()) => Phase::Done,
            Err(message) => Phase::Failed(message),
        });
    });
}

pub(super) fn copy_coordinated(source: &Path, archive: &Path) -> Result<(), String> {
    let coordinator = NSFileCoordinator::new();
    let url = NSURL::fileURLWithPath(&NSString::from_str(&source.to_string_lossy()));
    let copied: RefCell<Result<(), String>> =
        RefCell::new(Err("The file provider did not hand the files over.".into()));
    let mut error: Option<Retained<NSError>> = None;
    let reader = block2::StackBlock::new(|given: std::ptr::NonNull<NSURL>| {
        let given = unsafe { given.as_ref() };
        *copied.borrow_mut() = match given.path() {
            Some(p) => fs::copy(p.to_string(), archive)
                .map(|_| ())
                .map_err(|e| format!("Could not read the files: {e}")),
            None => Err("The picked item has no path.".into()),
        };
    });
    coordinator.coordinateReadingItemAtURL_options_error_byAccessor(
        &url,
        NSFileCoordinatorReadingOptions::ForUploading,
        Some(&mut error),
        &reader,
    );
    if let Some(error) = error {
        return Err(format!(
            "Could not open the files: {}",
            error.localizedDescription()
        ));
    }
    copied.into_inner()
}

/// Copies the picked folder or ZIP into `target`.
fn import(source: &Path, documents: &Path, target: &Path) -> Result<(), String> {
    let staging = documents.join(".import");
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
    let archive = staging.join("game.zip");
    copy_coordinated(source, &archive)?;

    let unpacked = staging.join("files");
    let file = fs::File::open(&archive).map_err(|e| e.to_string())?;
    crate::unzip::unpack_with_progress(BufReader::with_capacity(1 << 20, file), &unpacked, |f| {
        set_phase(Phase::Copying(f))
    })
    .map_err(|_| "That isn't a folder or a ZIP file the game can read.".to_string())?;
    let Some(found) = super::game_folder(&unpacked, 3) else {
        let _ = fs::remove_dir_all(&staging);
        return Err(
            "That doesn't look like Robot Arena 2: there's no Components.cfz inside. Pick the game's install folder."
                .into(),
        );
    };
    let _ = fs::remove_dir_all(target);
    fs::rename(&found, target).map_err(|e| e.to_string())?;
    let _ = fs::remove_dir_all(&staging);
    Ok(())
}
