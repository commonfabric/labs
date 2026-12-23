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

JNIEXPORT jlong JNICALL ENTRY(withReplica)(JNIEnv *env, jclass cls, jstring dir, jbyteArray key, jboolean erase) {
    if ((*env)->GetArrayLength(env, key) != 32) return 0;
    const char *base = (*env)->GetStringUTFChars(env, dir, NULL);
    if (!base) return 0;
    unsigned char bytes[32];
    (*env)->GetByteArrayRegion(env, key, 0, 32, (jbyte *)bytes);
    jlong result = 0;
    if (!(*env)->ExceptionCheck(env)) {
        result = erase ? ui_erase_local(base, bytes, sizeof bytes)
                       : (jlong)(intptr_t)ui_session_with_replica(base, bytes, sizeof bytes);
    }
    for (volatile unsigned char *p = bytes; p < bytes + sizeof bytes; ++p) *p = 0;
    (*env)->ReleaseStringUTFChars(env, dir, base);
    return result;
}

JNIEXPORT jboolean JNICALL ENTRY(forget)(JNIEnv *env, jclass cls, jlong session) {
    return ui_session_forget_replica((const UiSession *)(intptr_t)session);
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

JNIEXPORT jlong JNICALL ENTRY(web)(JNIEnv *env, jclass cls, jlong session, jstring address) {
    const char *name = (*env)->GetStringUTFChars(env, address, NULL);
    if (!name) return 0;
    UiHost *host = ui_web_open((UiSession *)(intptr_t)session, name);
    (*env)->ReleaseStringUTFChars(env, address, name);
    return (jlong)(intptr_t)host;
}

JNIEXPORT jboolean JNICALL ENTRY(decide)(JNIEnv *env, jclass cls, jlong handle,
                                         jlong seq, jlong id, jboolean confirmed) {
    return ui_web_decide(HOST, seq, id, confirmed);
}

// JNI strings use modified UTF-8. Keep frame and event bytes in standard UTF-8.
static jbyteArray take_json(JNIEnv *env, char *frame) {
    if (!frame) return NULL;
    jsize length = (jsize)strlen(frame);
    jbyteArray data = (*env)->NewByteArray(env, length);
    if (data) (*env)->SetByteArrayRegion(env, data, 0, length, (const jbyte *)frame);
    ui_release(frame);
    return data;
}

JNIEXPORT jbyteArray JNICALL ENTRY(next)(JNIEnv *env, jclass cls, jlong handle) {
    return take_json(env, ui_next(HOST));
}

JNIEXPORT jlong JNICALL ENTRY(request)(JNIEnv *env, jclass cls, jlong session, jbyteArray data) {
    jsize length = (*env)->GetArrayLength(env, data);
    jbyte *bytes = (*env)->GetByteArrayElements(env, data, NULL);
    if (!bytes) return 0;
    UiFeed *feed = ui_request_open((UiSession *)(intptr_t)session,
                                   (const unsigned char *)bytes, (size_t)length);
    (*env)->ReleaseByteArrayElements(env, data, bytes, JNI_ABORT);
    return (jlong)(intptr_t)feed;
}

JNIEXPORT jbyteArray JNICALL ENTRY(receive)(JNIEnv *env, jclass cls, jlong feed) {
    return take_json(env, ui_receive((UiFeed *)(intptr_t)feed));
}

JNIEXPORT void JNICALL ENTRY(cancel)(JNIEnv *env, jclass cls, jlong feed) {
    ui_cancel((UiFeed *)(intptr_t)feed);
}

JNIEXPORT void JNICALL ENTRY(finish)(JNIEnv *env, jclass cls, jlong feed) {
    ui_feed_close((UiFeed *)(intptr_t)feed);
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
