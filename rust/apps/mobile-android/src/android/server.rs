//! What a connection to a server needs: whom Android trusts, keys that never leave the
//! phone, whether there is a network, and the system browser. And how the phone writes a
//! time.

use super::*;

bind! { TrustManager => "javax.net.ssl.TrustManager", }
bind! { TrustManagerFactory => "javax.net.ssl.TrustManagerFactory",
    methods {
        static fn get_default_algorithm() -> JString,
        static fn get_instance(algorithm: JString) -> TrustManagerFactory,
        fn get_trust_managers() -> TrustManager[],
        fn init(store: KeyStore),
    },
}
bind! { X509TrustManager => "javax.net.ssl.X509TrustManager", }
bind! { X509TrustManagerExtensions => "android.net.http.X509TrustManagerExtensions",
    constructors { fn new(manager: X509TrustManager) },
    methods {
        fn check_server_trusted(chain: X509Certificate[], kind: JString, host: JString) -> JList,
    },
}
bind! { InputStream => "java.io.InputStream", }
bind! { ByteArrayInputStream => "java.io.ByteArrayInputStream",
    is_instance_of = { InputStream },
    constructors { fn new(bytes: jbyte[]) },
}
bind! { Certificate => "java.security.cert.Certificate", }
bind! { X509Certificate => "java.security.cert.X509Certificate",
    is_instance_of = { Certificate },
}
bind! { CertificateFactory => "java.security.cert.CertificateFactory",
    methods {
        static fn get_instance(kind: JString) -> CertificateFactory,
        fn generate_certificate(data: InputStream) -> Certificate,
    },
}

bind! { Key => "java.security.Key", }
bind! { SecretKey => "javax.crypto.SecretKey",
    is_instance_of = { Key },
}
bind! { LoadStoreParameter => "java.security.KeyStore$LoadStoreParameter", }
bind! { KeyStore => "java.security.KeyStore",
    methods {
        static fn get_instance(kind: JString) -> KeyStore,
        fn delete_entry(name: JString),
        fn get_key(name: JString, password: jchar[]) -> Key,
        fn load(parameter: LoadStoreParameter),
    },
}
bind! { AlgorithmParameterSpec => "java.security.spec.AlgorithmParameterSpec", }
bind! { KeyGenParameterSpec => "android.security.keystore.KeyGenParameterSpec",
    is_instance_of = { AlgorithmParameterSpec },
}
bind! { KeyGenParameterSpecBuilder => "android.security.keystore.KeyGenParameterSpec$Builder",
    constructors { fn new(name: JString, purposes: jint) },
    methods {
        fn build() -> KeyGenParameterSpec,
        fn set_block_modes(modes: JString[]) -> KeyGenParameterSpecBuilder,
        fn set_encryption_paddings(paddings: JString[]) -> KeyGenParameterSpecBuilder,
        fn set_key_size(bits: jint) -> KeyGenParameterSpecBuilder,
    },
}
bind! { KeyGenerator => "javax.crypto.KeyGenerator",
    methods {
        static fn get_instance(algorithm: JString, provider: JString) -> KeyGenerator,
        fn generate_key() -> SecretKey,
        fn init(parameters: AlgorithmParameterSpec),
    },
}
bind! { GcmParameterSpec => "javax.crypto.spec.GCMParameterSpec",
    is_instance_of = { AlgorithmParameterSpec },
    constructors { fn new(tag_bits: jint, nonce: jbyte[]) },
}
bind! { Cipher => "javax.crypto.Cipher",
    methods {
        static fn get_instance(transformation: JString) -> Cipher,
        fn do_final(data: jbyte[]) -> jbyte[],
        fn get_nonce { sig = () -> jbyte[], name = "getIV" },
        fn start { sig = (mode: jint, key: Key), name = "init" },
        fn start_with {
            sig = (mode: jint, key: Key, parameters: AlgorithmParameterSpec),
            name = "init",
        },
        fn bind_to { sig = (context: jbyte[]), name = "updateAAD" },
    },
}

bind! { NetworkCallback => "android.net.ConnectivityManager$NetworkCallback", }
bind! { ConnectivityManager => "android.net.ConnectivityManager",
    methods {
        fn is_active_network_metered() -> jboolean,
        fn register_default_network_callback(callback: NetworkCallback, handler: Handler),
    },
}
bind! { PowerManager => "android.os.PowerManager",
    methods { fn is_power_save_mode() -> jboolean },
}

bind! { Build => "android.os.Build",
    fields { static model { sig = JString, name = "MODEL", get = model } },
}
bind! { DateUtils => "android.text.format.DateUtils",
    methods {
        static fn format_date_time(context: Context, at: jlong, flags: jint) -> JString,
    },
}
bind! { SystemClock => "android.os.SystemClock",
    methods {
        static fn elapsed_realtime() -> jlong,
        static fn uptime_millis() -> jlong,
    },
}
