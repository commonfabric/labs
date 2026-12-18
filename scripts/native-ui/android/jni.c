#include <jni.h>
#include <string.h>
#include "../host/ui.h"

#define ENTRY(name) Java_dev_commonfabric_ui_Session_##name
#define HOST ((UiHost *)(intptr_t)handle)

JNIEXPORT jlong JNICALL ENTRY(start)(JNIEnv *env, jclass cls, jstring dir) {
    const char *base = (*env)->GetStringUTFChars(env, dir, NULL);
    if (!base) return 0;
    UiSession *session = ui_session_open(base);
    (*env)->ReleaseStringUTFChars(env, dir, base);
    return (jlong)(intptr_t)session;
}

JNIEXPORT void JNICALL ENTRY(end)(JNIEnv *env, jclass cls, jlong session) {
    ui_session_close((UiSession *)(intptr_t)session);
}

JNIEXPORT jlong JNICALL ENTRY(open)(JNIEnv *env, jclass cls, jlong session, jstring app,
                                    jstring target, jlong focus) {
    const char *name = (*env)->GetStringUTFChars(env, app, NULL);
    const char *slot = name ? (*env)->GetStringUTFChars(env, target, NULL) : NULL;
    UiHost *host = slot ? ui_surface_open((UiSession *)(intptr_t)session, name, slot, focus) : NULL;
    if (slot) (*env)->ReleaseStringUTFChars(env, target, slot);
    if (name) (*env)->ReleaseStringUTFChars(env, app, name);
    return (jlong)(intptr_t)host;
}

// JNI strings use modified UTF-8. Keep frame and event bytes in standard UTF-8.
JNIEXPORT jbyteArray JNICALL ENTRY(next)(JNIEnv *env, jclass cls, jlong handle) {
    char *frame = ui_next(HOST);
    if (!frame) return NULL;
    jsize length = (jsize)strlen(frame);
    jbyteArray data = (*env)->NewByteArray(env, length);
    if (data) (*env)->SetByteArrayRegion(env, data, 0, length, (const jbyte *)frame);
    ui_release(frame);
    return data;
}

JNIEXPORT jboolean JNICALL ENTRY(event)(JNIEnv *env, jclass cls, jlong handle, jbyteArray data) {
    jsize length = (*env)->GetArrayLength(env, data);
    jbyte *bytes = (*env)->GetByteArrayElements(env, data, NULL);
    if (!bytes) return JNI_FALSE;
    bool ok = ui_event(HOST, (const uint8_t *)bytes, length);
    (*env)->ReleaseByteArrayElements(env, data, bytes, JNI_ABORT);
    return ok;
}

JNIEXPORT void JNICALL ENTRY(stop)(JNIEnv *env, jclass cls, jlong handle) { ui_stop(HOST); }
JNIEXPORT void JNICALL ENTRY(release)(JNIEnv *env, jclass cls, jlong handle) { ui_surface_close(HOST); }
