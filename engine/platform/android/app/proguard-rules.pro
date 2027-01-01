-keep class com.asterune.bridge.BridgeNative { native <methods>; }
-keepclasseswithmembernames class com.asterune.bridge.GameActivity { native <methods>; }
-keepclassmembers class com.asterune.bridge.GameActivity {
    public void setKeyboardShown(boolean);
}
