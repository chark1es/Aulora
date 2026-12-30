//! What Android adds to the background thread of `aulora-account`: the sealed file with the
//! sign-ins, whom to trust, and how that thread wakes the main one.

mod keys;
mod trust;
mod vault;

use std::path::Path;

use aulora_account::{Notes, shelf::Place, thread::Net};
use aulora_screens::stores::Stores;
use jni::{
    Env, JavaVM,
    errors::{Error, Result},
    refs::{LoaderContext, Reference},
    sys::jint,
};

use self::vault::Vault;
pub use self::{
    keys::PhoneKeys,
    trust::{AndroidTrust, report},
    vault::{Sealing, open, replace, seal, split},
};
use crate::{android::*, app::VERSION};

/// `folder` is private to the app and left out of backups. Without one, nothing is kept.
pub fn start(env: &mut Env, folder: Option<&Path>, notes: Notes) -> Result<Net> {
    load_bindings(env)?;
    let wake = waker(env, NEWS)?;
    let file = folder.map(|folder| folder.join("accounts"));
    let left = file.as_deref().map(vault::left);
    let net = Net::start(
        VERSION,
        format!("Aulora/{VERSION} (Android)"),
        move || Vault::new(file),
        AndroidTrust::new,
        wake,
    );
    let net = net.map_err(|_| Error::NullPtr("network thread"))?;
    Ok(match left {
        Some(left) => net.noting(left, notes),
        None => net,
    })
}

/// The accounts' stores, beside the sign-ins. Each has a thread of its own, which wakes the
/// main one in the same way.
pub fn stores(env: &mut Env, folder: Option<&Path>, notes: Notes) -> Result<Stores<PhoneKeys>> {
    let place = folder.map(|folder| Place::new(folder.join("stores"), || PhoneKeys));
    Ok(Stores::new(place, waker(env, NEWS)?).noting(notes))
}

/// What the main thread is woken for: something from the network or a store, or from a call.
pub const NEWS: jint = 0;
pub const CALLS: jint = 1;

/// Has the main thread look at one of those. It can be called from any thread.
pub fn waker(env: &mut Env, what: jint) -> Result<impl Fn() -> bool + Send + Sync + use<>> {
    let looper = Looper::get_main_looper(env)?;
    let handler = Handler::new(env, &looper)?;
    let handler = env.new_global_ref(&handler)?;
    let notice = NetNotice::new(env, 0, what)?;
    let notice = env.new_global_ref(&notice)?;
    Ok(move || with_env(|env| handler.post(env, &notice)) == Ok(true))
}

/// Looks up every class that the background thread uses, on the main thread and before
/// it starts. A thread that Rust made only finds Android's own classes, and a name that is
/// wrong shows at once and not in the middle of a connection.
fn load_bindings(env: &mut Env) -> Result<()> {
    macro_rules! load {
        ($($class:ident),* $(,)?) => {
            $(<$class as Reference>::lookup_class(env, &LoaderContext::default())?;)*
        };
    }
    load!(
        AlgorithmParameterSpec,
        Bitmap,
        ByteArrayInputStream,
        ByteArrayOutputStream,
        ByteBuffer,
        Certificate,
        CertificateFactory,
        Cipher,
        CompressFormat,
        ContentResolver,
        ContentValues,
        Cursor,
        GcmParameterSpec,
        Handler,
        ImageDecoder,
        ImageInfo,
        ImageSource,
        InputStream,
        Key,
        KeyGenParameterSpec,
        KeyGenParameterSpecBuilder,
        KeyGenerator,
        KeyStore,
        LoadStoreParameter,
        NetNotice,
        OnHeaderDecodedListener,
        OutputStream,
        ParcelFileDescriptor,
        PictureListener,
        PixelSize,
        Runnable,
        SecretKey,
        TrustManager,
        TrustManagerFactory,
        Uri,
        X509Certificate,
        X509TrustManager,
        X509TrustManagerExtensions,
    );
    Ok(())
}

/// Calls Android from this thread. A Java exception ends here, as the names of its class
/// and of the classes of what caused it. There is none if something else went wrong.
pub fn with_env<T>(
    call: impl FnOnce(&mut Env) -> Result<T>,
) -> std::result::Result<T, Vec<String>> {
    let Ok(vm) = JavaVM::singleton() else {
        return Err(Vec::new());
    };
    let result = vm.attach_current_thread(|env| {
        let result = call(env);
        Ok::<_, Error>(match result {
            Ok(found) => Ok(found),
            Err(_) => {
                let names = thrown(env);
                env.exception_clear();
                Err(names.unwrap_or_default())
            }
        })
    });
    result.unwrap_or_else(|_| Err(Vec::new()))
}

/// The names of the error that Java has thrown and of its causes, and takes it away.
pub fn thrown(env: &mut Env) -> Result<Vec<String>> {
    let mut names = Vec::new();
    let mut next = env.exception_occurred();
    env.exception_clear();
    while let Some(exception) = next.filter(|_| names.len() < 10) {
        let class = env.get_object_class(&exception)?;
        names.push(class.get_name(env)?.try_to_string(env)?);
        let cause = exception.get_cause(env)?;
        next = (!cause.is_null()).then_some(cause);
    }
    Ok(names)
}
