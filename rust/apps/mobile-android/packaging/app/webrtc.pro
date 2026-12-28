# libwebrtc's C++ finds its Java classes and their members by name, and nothing lists which.
# So all of them stay, except in one class.
-keep class !livekit.org.jni_zero.JniZero,livekit.org.** { *; }
# This one also has a method that hands C++ another class loader. It uses JniZeroJni, which
# LiveKit's archive doesn't have. Nothing calls that method, so it may go. If something ever
# does, it stays, and check-apk.sh finds the class that is missing.
-keep class livekit.org.jni_zero.JniZero {
    java.lang.Object[] init();
    void crashIfMultiplexingMisaligned(long, long);
}
-dontwarn livekit.org.jni_zero.JniZeroJni
