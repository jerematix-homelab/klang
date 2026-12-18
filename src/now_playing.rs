//! iPhone: what plays, on the lock screen, in Control Center and the Dynamic
//! Island (MPNowPlayingInfoCenter), and their buttons (MPRemoteCommandCenter)
//! back into klang.


use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool};
use objc2::{class, msg_send};

#[link(name = "MediaPlayer", kind = "framework")]
unsafe extern "C" {
    static MPMediaItemPropertyTitle: &'static AnyObject;
    static MPMediaItemPropertyArtist: &'static AnyObject;
    static MPMediaItemPropertyAlbumTitle: &'static AnyObject;
    static MPMediaItemPropertyPlaybackDuration: &'static AnyObject;
    static MPMediaItemPropertyArtwork: &'static AnyObject;
    static MPNowPlayingInfoPropertyElapsedPlaybackTime: &'static AnyObject;
    static MPNowPlayingInfoPropertyPlaybackRate: &'static AnyObject;
}

#[link(name = "AVFAudio", kind = "framework")]
unsafe extern "C" {
    static AVAudioSessionInterruptionNotification: &'static AnyObject;
    static AVAudioSessionMediaServicesWereResetNotification: &'static AnyObject;
    static AVAudioSessionInterruptionTypeKey: &'static AnyObject;
    static AVAudioSessionInterruptionOptionKey: &'static AnyObject;
}

#[link(name = "CallKit", kind = "framework")]
unsafe extern "C" {}

fn audio_session() -> Option<*mut AnyObject> {
    let class = objc2::runtime::AnyClass::get(c"AVAudioSession")?;
    let session: *mut AnyObject = unsafe { msg_send![class, sharedInstance] };
    (!session.is_null()).then_some(session)
}

/// Take the audio for klang: the Playback category (music plays with the
/// ring/silent switch on silent and in the background, like every music app)
/// and an active session. Only while music plays: an active session stops
/// other apps' audio and keeps the audio hardware and klang awake.
pub fn activate_session() {
    let Some(session) = audio_session() else {
        return;
    };
    unsafe {
        let category = ns_string("AVAudioSessionCategoryPlayback");
        let mut error: *mut AnyObject = std::ptr::null_mut();
        let set: Bool = msg_send![session, setCategory: &*category, error: &mut error];
        if !set.as_bool() {
            log(&format!("klang: no Playback category: {}", describe(error)));
        }
        let mut error: *mut AnyObject = std::ptr::null_mut();
        let active: Bool = msg_send![session, setActive: Bool::YES, error: &mut error];
        if !active.as_bool() {
            log(&format!("klang: audio session not active: {}", describe(error)));
        }
    }
}

/// Give the audio back once klang has been quiet for a while, so iOS can
/// suspend it. Other apps are not told to play on: the listener stopped
/// them by choosing klang.
pub fn deactivate_session() {
    let Some(session) = audio_session() else {
        return;
    };
    unsafe {
        let mut error: *mut AnyObject = std::ptr::null_mut();
        let done: Bool = msg_send![session, setActive: Bool::NO, error: &mut error];
        if !done.as_bool() {
            log(&format!("klang: audio session stays active: {}", describe(error)));
        }
    }
}

#[link(name = "Foundation", kind = "framework")]
unsafe extern "C" {
    fn NSLog(format: *const AnyObject, ...);
}

/// A line in the system log (Console.app, `log stream`): stderr goes nowhere on an iPhone.
fn log(message: &str) {
    unsafe { NSLog(Retained::as_ptr(&ns_string("%@")), Retained::as_ptr(&ns_string(message))) }
}

/// An NSError's text.
fn describe(error: *mut AnyObject) -> String {
    if error.is_null() {
        return "unknown error".into();
    }
    unsafe {
        let text: *mut AnyObject = msg_send![error, localizedDescription];
        let utf8: *const std::ffi::c_char = if text.is_null() { std::ptr::null() } else { msg_send![text, UTF8String] };
        if utf8.is_null() {
            return "unknown error".into();
        }
        std::ffi::CStr::from_ptr(utf8).to_string_lossy().into_owned()
    }
}

/// Whether a call (phone, FaceTime, or any app's CallKit call) is going on:
/// music interrupted by a call goes on after it, however long it took.
pub fn in_call() -> bool {
    // One observer for the app's life; it keeps the list of calls current.
    static OBSERVER: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let observer = *OBSERVER.get_or_init(|| match objc2::runtime::AnyClass::get(c"CXCallObserver") {
        Some(class) => unsafe {
            let observer: *mut AnyObject = msg_send![class, new];
            observer as usize
        },
        None => 0,
    });
    if observer == 0 {
        return false;
    }
    unsafe {
        let calls: *mut AnyObject = msg_send![observer as *mut AnyObject, calls];
        if calls.is_null() {
            return false;
        }
        let count: usize = msg_send![calls, count];
        (0..count).any(|index| {
            let call: *mut AnyObject = msg_send![calls, objectAtIndex: index];
            if call.is_null() {
                return false;
            }
            let ended: Bool = msg_send![call, hasEnded];
            !ended.as_bool()
        })
    }
}

/// What happened to the audio session.
pub enum Session {
    /// A call, Siri, an alarm took the audio: the output stopped.
    Began,
    /// It is back; `resume` when iOS says playing on is expected.
    Ended { resume: bool },
    /// iOS restarted its media services: every output is gone.
    Reset,
}

/// Hear about interruptions of the audio session, on whatever thread iOS
/// posts them, also in the background. Once.
pub fn observe_session(on: impl Fn(Session) + Send + Sync + 'static) {
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if DONE.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    // The call observer starts now, so it knows the calls when one rings.
    let _ = in_call();
    let on = std::sync::Arc::new(on);
    unsafe {
        let center: *mut AnyObject = msg_send![class!(NSNotificationCenter), defaultCenter];
        if center.is_null() {
            return;
        }
        let none: *mut AnyObject = std::ptr::null_mut();
        let interrupted = {
            let on = on.clone();
            RcBlock::new(move |note: *mut AnyObject| {
                if note.is_null() {
                    return;
                }
                let info: *mut AnyObject = msg_send![note, userInfo];
                if info.is_null() {
                    return;
                }
                let value = |key: &AnyObject| -> usize {
                    let number: *mut AnyObject = msg_send![info, objectForKey: key];
                    if number.is_null() { 0 } else { msg_send![number, unsignedIntegerValue] }
                };
                // AVAudioSessionInterruptionTypeBegan = 1, Ended = 0;
                // AVAudioSessionInterruptionOptionShouldResume = 1.
                match value(AVAudioSessionInterruptionTypeKey) {
                    1 => on(Session::Began),
                    _ => on(Session::Ended { resume: value(AVAudioSessionInterruptionOptionKey) & 1 == 1 }),
                }
            })
        };
        let reset = RcBlock::new(move |_note: *mut AnyObject| on(Session::Reset));
        let _: *mut AnyObject = msg_send![center, addObserverForName: AVAudioSessionInterruptionNotification, object: none, queue: none, usingBlock: &*interrupted];
        let _: *mut AnyObject = msg_send![center, addObserverForName: AVAudioSessionMediaServicesWereResetNotification, object: none, queue: none, usingBlock: &*reset];
    }
}

/// A button pressed outside the app.
pub enum Remote {
    Play,
    Pause,
    Toggle,
    Next,
    Previous,
    Seek(f64),
}

/// Hook up the lock screen buttons to `on`, which runs on whatever thread
/// MediaPlayer calls from, also while the app is in the background. Once.
pub fn install(on: impl Fn(Remote) + Send + Sync + 'static) {
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if DONE.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    let on = std::sync::Arc::new(on);
    unsafe {
        let center: *mut AnyObject = msg_send![class!(MPRemoteCommandCenter), sharedCommandCenter];
        if center.is_null() {
            return;
        }
        let add = |command: *mut AnyObject, make: fn(*mut AnyObject) -> Option<Remote>| {
            let on = on.clone();
            let handler = RcBlock::new(move |event: *mut AnyObject| -> isize {
                if let Some(remote) = make(event) {
                    on(remote);
                }
                0 // MPRemoteCommandHandlerStatusSuccess
            });
            let _: () = msg_send![command, setEnabled: Bool::YES];
            let _: *mut AnyObject = msg_send![command, addTargetWithHandler: &*handler];
        };
        add(msg_send![center, playCommand], |_| Some(Remote::Play));
        add(msg_send![center, pauseCommand], |_| Some(Remote::Pause));
        add(msg_send![center, togglePlayPauseCommand], |_| Some(Remote::Toggle));
        add(msg_send![center, nextTrackCommand], |_| Some(Remote::Next));
        add(msg_send![center, previousTrackCommand], |_| Some(Remote::Previous));
        add(msg_send![center, changePlaybackPositionCommand], |event| {
            let seconds: f64 = msg_send![event, positionTime];
            Some(Remote::Seek(seconds))
        });
    }
}

fn ns_string(text: &str) -> Retained<AnyObject> {
    let c = std::ffi::CString::new(text.replace('\0', "")).unwrap_or_default();
    unsafe { msg_send![class!(NSString), stringWithUTF8String: c.as_ptr()] }
}

fn number(value: f64) -> Retained<AnyObject> {
    unsafe { msg_send![class!(NSNumber), numberWithDouble: value] }
}

/// The lock screen's cover, kept while the song's cover stays the same.
struct Artwork(String, Retained<AnyObject>);
// SAFETY: an MPMediaItemArtwork is not changed after it was made.
unsafe impl Send for Artwork {}
static ARTWORK: std::sync::Mutex<Option<Artwork>> = std::sync::Mutex::new(None);

/// The cover as the lock screen takes it, made once per cover (`key`): a new
/// one at every update had iOS take in the picture again each time.
fn artwork(key: &str, bytes: &[u8]) -> Option<Retained<AnyObject>> {
    let mut kept = ARTWORK.lock().unwrap();
    if let Some(Artwork(id, artwork)) = kept.as_ref() {
        if id == key {
            return Some(artwork.clone());
        }
    }
    unsafe {
        let data: Retained<AnyObject> = msg_send![class!(NSData), dataWithBytes: bytes.as_ptr() as *const std::ffi::c_void, length: bytes.len()];
        let image: Option<Retained<AnyObject>> = msg_send![class!(UIImage), imageWithData: &*data];
        let image = image?;
        let size: CGSize = msg_send![&*image, size];
        let keep = image.clone();
        let handler = RcBlock::new(move |_size: CGSize| -> *mut AnyObject { Retained::as_ptr(&keep) as *mut AnyObject });
        let allocated: objc2::rc::Allocated<AnyObject> = msg_send![class!(MPMediaItemArtwork), alloc];
        let artwork: Option<Retained<AnyObject>> = msg_send![allocated, initWithBoundsSize: size, requestHandler: &*handler];
        let artwork = artwork?;
        *kept = Some(Artwork(key.to_owned(), artwork.clone()));
        Some(artwork)
    }
}

/// Show a song (or nothing, with `None`). `cover` is the cover's id and the
/// picture's file bytes.
pub fn show(song: Option<(&str, &str, &str, u64)>, elapsed: u64, playing: bool, cover: Option<(&str, &[u8])>) {
    unsafe {
        let center: *mut AnyObject = msg_send![class!(MPNowPlayingInfoCenter), defaultCenter];
        if center.is_null() {
            return;
        }
        let Some((title, artist, album, duration)) = song else {
            let none: *mut AnyObject = std::ptr::null_mut();
            let _: () = msg_send![center, setNowPlayingInfo: none];
            return;
        };
        let info: Retained<AnyObject> = msg_send![class!(NSMutableDictionary), dictionary];
        let set = |key: &AnyObject, value: &AnyObject| {
            let _: () = msg_send![&*info, setObject: value, forKey: key];
        };
        set(MPMediaItemPropertyTitle, &ns_string(title));
        set(MPMediaItemPropertyArtist, &ns_string(artist));
        set(MPMediaItemPropertyAlbumTitle, &ns_string(album));
        set(MPMediaItemPropertyPlaybackDuration, &number(duration as f64));
        set(MPNowPlayingInfoPropertyElapsedPlaybackTime, &number(elapsed as f64));
        set(MPNowPlayingInfoPropertyPlaybackRate, &number(if playing { 1.0 } else { 0.0 }));
        if let Some(artwork) = cover.and_then(|(key, bytes)| artwork(key, bytes)) {
            set(MPMediaItemPropertyArtwork, &artwork);
        }
        let _: () = msg_send![center, setNowPlayingInfo: &*info];
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CGSize {
    width: f64,
    height: f64,
}
unsafe impl objc2::encode::Encode for CGSize {
    const ENCODING: objc2::encode::Encoding =
        objc2::encode::Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
}
unsafe impl objc2::encode::RefEncode for CGSize {
    const ENCODING_REF: objc2::encode::Encoding = objc2::encode::Encoding::Pointer(&<Self as objc2::encode::Encode>::ENCODING);
}
