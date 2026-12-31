# The JNI shim finds these by name.
-keep class com.tinyhlds.Jni { native <methods>; }
-keep class com.tinyhlds.LogBridge { void onLog(int, byte[]); }
