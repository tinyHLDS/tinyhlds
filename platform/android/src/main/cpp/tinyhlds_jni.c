/*
 * JNI shim between com.tinyhlds.Jni and the C ABI in include/tinyhlds.h.
 *
 * Strings cross as UTF-8 byte arrays, not jstring: JNI's "UTF" functions use modified
 * UTF-8, which differs from the UTF-8 the library speaks for characters outside the BMP.
 *
 * The log callback runs on the server's threads. A thread the JVM does not know is
 * attached on its first message and detached when it ends (a pthread key destructor).
 * Each handle holds a global ref to the Kotlin sink, deleted after tinyhlds_stop has
 * joined the server threads, so no callback can see it freed.
 */
#include <jni.h>
#include <pthread.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#include "tinyhlds.h"

static JavaVM *g_vm;
static pthread_key_t g_detach_key;
static pthread_once_t g_key_once = PTHREAD_ONCE_INIT;

/* One running server: the library handle and the sink its log lines go to. */
typedef struct {
    TinyHlds *h;
    jobject sink;     /* global ref to a com.tinyhlds.LogBridge */
    jmethodID on_log; /* LogBridge.onLog(int, byte[]) */
} Ctx;

JNIEXPORT jint JNI_OnLoad(JavaVM *vm, void *reserved) {
    (void)reserved;
    g_vm = vm;
    return JNI_VERSION_1_6;
}

static void detach_thread(void *unused) {
    (void)unused;
    (*g_vm)->DetachCurrentThread(g_vm);
}

static void make_detach_key(void) { pthread_key_create(&g_detach_key, detach_thread); }

/* The JNIEnv of this thread, attaching it first if the JVM does not know it. */
static JNIEnv *thread_env(void) {
    JNIEnv *env = NULL;
    jint rc = (*g_vm)->GetEnv(g_vm, (void **)&env, JNI_VERSION_1_6);
    if (rc == JNI_OK) {
        return env;
    }
    if (rc != JNI_EDETACHED || (*g_vm)->AttachCurrentThread(g_vm, &env, NULL) != JNI_OK) {
        return NULL;
    }
    /* A non-null value makes the destructor run when this thread ends. */
    pthread_once(&g_key_once, make_detach_key);
    pthread_setspecific(g_detach_key, (void *)1);
    return env;
}

static void on_log(int32_t level, const char *msg, void *user) {
    Ctx *ctx = (Ctx *)user;
    JNIEnv *env = thread_env();
    if (env == NULL) {
        return;
    }
    jsize len = (jsize)strlen(msg);
    jbyteArray bytes = (*env)->NewByteArray(env, len);
    if (bytes == NULL) {
        (*env)->ExceptionClear(env);
        return;
    }
    (*env)->SetByteArrayRegion(env, bytes, 0, len, (const jbyte *)msg);
    (*env)->CallVoidMethod(env, ctx->sink, ctx->on_log, (jint)level, bytes);
    /* A throwing sink must not leave an exception pending on a server thread. */
    if ((*env)->ExceptionCheck(env)) {
        (*env)->ExceptionDescribe(env);
        (*env)->ExceptionClear(env);
    }
    /* Native threads never return to Java, so their local refs are freed here. */
    (*env)->DeleteLocalRef(env, bytes);
}

/* A NUL-terminated copy of a byte array, or NULL. Free it with free(). */
static char *c_string(JNIEnv *env, jbyteArray bytes) {
    jsize len = (*env)->GetArrayLength(env, bytes);
    char *out = malloc((size_t)len + 1);
    if (out == NULL) {
        return NULL;
    }
    (*env)->GetByteArrayRegion(env, bytes, 0, len, (jbyte *)out);
    out[len] = '\0';
    return out;
}

JNIEXPORT jlong JNICALL Java_com_tinyhlds_Jni_start(JNIEnv *env, jobject thiz, jbyteArray config,
                                                    jobject sink) {
    (void)thiz;
    jclass cls = (*env)->GetObjectClass(env, sink);
    jmethodID on_log_id = (*env)->GetMethodID(env, cls, "onLog", "(I[B)V");
    (*env)->DeleteLocalRef(env, cls);
    if (on_log_id == NULL) {
        return 0; /* NoSuchMethodError is pending and is thrown on return */
    }
    char *json = c_string(env, config);
    Ctx *ctx = calloc(1, sizeof *ctx);
    if (json == NULL || ctx == NULL) {
        free(json);
        free(ctx);
        return 0;
    }
    ctx->sink = (*env)->NewGlobalRef(env, sink);
    ctx->on_log = on_log_id;
    ctx->h = tinyhlds_start(json, on_log, ctx);
    free(json);
    if (ctx->h == NULL) {
        /* The error went to the sink before tinyhlds_start returned. */
        (*env)->DeleteGlobalRef(env, ctx->sink);
        free(ctx);
        return 0;
    }
    return (jlong)(intptr_t)ctx;
}

JNIEXPORT jint JNICALL Java_com_tinyhlds_Jni_command(JNIEnv *env, jobject thiz, jlong handle,
                                                     jbyteArray cmd) {
    (void)thiz;
    Ctx *ctx = (Ctx *)(intptr_t)handle;
    char *text = c_string(env, cmd);
    if (text == NULL) {
        return TINYHLDS_ERR_INTERNAL;
    }
    int32_t rc = tinyhlds_command(ctx->h, text);
    free(text);
    return rc;
}

JNIEXPORT void JNICALL Java_com_tinyhlds_Jni_stop(JNIEnv *env, jobject thiz, jlong handle) {
    (void)thiz;
    Ctx *ctx = (Ctx *)(intptr_t)handle;
    tinyhlds_stop(ctx->h); /* joins the server threads: no callback runs after this */
    (*env)->DeleteGlobalRef(env, ctx->sink);
    free(ctx);
}

JNIEXPORT jstring JNICALL Java_com_tinyhlds_Jni_version(JNIEnv *env, jobject thiz) {
    (void)thiz;
    return (*env)->NewStringUTF(env, tinyhlds_version()); /* ASCII */
}
