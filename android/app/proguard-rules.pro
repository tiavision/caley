# mime4j finds its message builder and its charsets by name
-keep class org.apache.james.mime4j.** { *; }
-dontwarn org.apache.james.mime4j.**
-dontwarn org.slf4j.**
# optional parts of the libraries that are not on Android
-dontwarn com.google.re2j.**
-dontwarn org.jspecify.annotations.**
-dontwarn com.google.errorprone.annotations.**
-dontwarn javax.annotation.**
