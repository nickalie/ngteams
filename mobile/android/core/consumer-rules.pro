# Native code reaches JNA and the UniFFI bindings by reflection: keep them whole when an app minifies.
-keep class com.sun.jna.** { *; }
-keep class * implements com.sun.jna.** { *; }
-keep class com.nickalie.ngteams.core.ffi.** { *; }
-dontwarn java.awt.**
# The TLS verifier of the Rust library calls these classes through JNI only.
-keep, includedescriptorclasses class org.rustls.platformverifier.** { *; }
