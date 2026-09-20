# JNA needs its native callback machinery kept; R8 otherwise strips classes
# that are only reached reflectively and the app dies on first FFI call.
-keep class com.sun.jna.** { *; }
-keepclassmembers class * extends com.sun.jna.** { public *; }

# UniFFI-generated bindings are reached from native code.
-keep class uniffi.** { *; }
