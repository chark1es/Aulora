# libwebrtc's C++ finds its Java classes and their members by name, and nothing lists which.
-keep class livekit.org.** { *; }
# Notes for its compiler, which aren't in the archive.
-dontwarn livekit.org.**
