/* Diagnostic driver for the stand-alone gamut compute shader. */
#define GL_GLEXT_PROTOTYPES
#define _POSIX_C_SOURCE 200809L
#include <EGL/egl.h>
#include <EGL/eglext.h>
#include <GL/gl.h>
#include <GL/glext.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

static void fail(const char *message) {
    fprintf(stderr, "%s (EGL 0x%x)\n", message, eglGetError());
    exit(EXIT_FAILURE);
}

static void *read_file(const char *path, size_t *size) {
    FILE *file = fopen(path, "rb");
    if (!file || fseek(file, 0, SEEK_END)) fail(path);
    long length = ftell(file);
    if (length < 0 || fseek(file, 0, SEEK_SET)) fail(path);
    *size = (size_t)length;
    char *bytes = malloc(*size+1);
    if (!bytes || fread(bytes, 1, *size, file) != *size) fail(path);
    bytes[*size] = '\0';
    fclose(file);
    return bytes;
}

static EGLDisplay select_display(const char *choice) {
    PFNEGLGETPLATFORMDISPLAYEXTPROC platform =
        (PFNEGLGETPLATFORMDISPLAYEXTPROC)eglGetProcAddress("eglGetPlatformDisplayEXT");
    if (!platform) fail("EGL platform selection unavailable");
    if (strcmp(choice,"surfaceless") == 0)
        return platform(EGL_PLATFORM_SURFACELESS_MESA,EGL_DEFAULT_DISPLAY,NULL);
    PFNEGLQUERYDEVICESEXTPROC devices =
        (PFNEGLQUERYDEVICESEXTPROC)eglGetProcAddress("eglQueryDevicesEXT");
    PFNEGLQUERYDEVICESTRINGEXTPROC info =
        (PFNEGLQUERYDEVICESTRINGEXTPROC)eglGetProcAddress("eglQueryDeviceStringEXT");
    EGLDeviceEXT ids[16];
    EGLint count=0;
    if (!devices || !devices(16,ids,&count)) fail("EGL device listing unavailable");
    for (EGLint i=0;i<count;i++) {
        const char *node = info ? info(ids[i],EGL_DRM_RENDER_NODE_FILE_EXT) : NULL;
        const char *ext = info ? info(ids[i],EGL_EXTENSIONS) : NULL;
        fprintf(stderr,"device=%d render_node=%s extensions=%s\n",i,
                node ? node : "none",ext ? ext : "unknown");
        if (node && strcmp(choice,node)==0)
            return platform(EGL_PLATFORM_DEVICE_EXT,ids[i],NULL);
    }
    fail("requested DRM render node was not available through EGL");
    return EGL_NO_DISPLAY;
}

static GLuint compile(const char *source) {
    GLuint shader = glCreateShader(GL_COMPUTE_SHADER);
    glShaderSource(shader,1,&source,NULL);
    glCompileShader(shader);
    GLint ok;
    glGetShaderiv(shader,GL_COMPILE_STATUS,&ok);
    if (!ok) {
        char log[8192];
        glGetShaderInfoLog(shader,sizeof log,NULL,log);
        fprintf(stderr,"%s\n",log);
        fail("compute shader did not compile");
    }
    GLuint program=glCreateProgram();
    glAttachShader(program,shader);
    glLinkProgram(program);
    glGetProgramiv(program,GL_LINK_STATUS,&ok);
    if (!ok) fail("compute shader did not link");
    glDeleteShader(shader);
    return program;
}

static int compare(const void *a, const void *b) {
    double left = *(const double *)a, right = *(const double *)b;
    return (left>right)-(left<right);
}

static double ms(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC,&t);
    return t.tv_sec*1000.0+t.tv_nsec/1e6;
}

int main(int argc, char **argv) {
    if (argc!=5 && argc!=6) {
        fprintf(stderr,"Usage: %s surfaceless|/dev/dri/renderDNN shader input output_dir [scene2]\n",argv[0]);
        return EXIT_FAILURE;
    }
    if (argc==6 && strcmp(argv[5],"scene2")!=0) fail("unknown shader mode");
    int modes = argc==6 ? 1 : 5;
    EGLDisplay display=select_display(argv[1]);
    if (display==EGL_NO_DISPLAY || !eglInitialize(display,NULL,NULL) || !eglBindAPI(EGL_OPENGL_API))
        fail("EGL OpenGL initialization failed");
    const EGLint context_attrs[]={EGL_CONTEXT_MAJOR_VERSION,4,EGL_CONTEXT_MINOR_VERSION,3,
        EGL_CONTEXT_OPENGL_PROFILE_MASK,EGL_CONTEXT_OPENGL_CORE_PROFILE_BIT,EGL_NONE};
    EGLContext context=eglCreateContext(display,EGL_NO_CONFIG_KHR,EGL_NO_CONTEXT,context_attrs);
    if (context==EGL_NO_CONTEXT || !eglMakeCurrent(display,EGL_NO_SURFACE,EGL_NO_SURFACE,context))
        fail("headless OpenGL 4.3 unavailable");
    printf("GL renderer=%s version=%s\n",glGetString(GL_RENDERER),glGetString(GL_VERSION));
    size_t size, length;
    const char *code=read_file(argv[2],&length);
    void *input=read_file(argv[3],&size);
    if (!size || size%16 || size/16>65535*128) fail("invalid RGBA32F input size");
    GLuint count=(GLuint)(size/16);
    GLuint program=compile(code);
    GLuint buffers[2];
    glGenBuffers(2,buffers);
    for (int i=0;i<2;i++) {
        glBindBuffer(GL_SHADER_STORAGE_BUFFER,buffers[i]);
        glBufferData(GL_SHADER_STORAGE_BUFFER,size,i==0?input:NULL,GL_DYNAMIC_COPY);
        glBindBufferBase(GL_SHADER_STORAGE_BUFFER,(GLuint)i,buffers[i]);
    }
    free(input);
    free((void *)code);
    void *dest=malloc(size);
    if (!dest) fail("cannot allocate readback");
    glUseProgram(program);
    glUniform1ui(glGetUniformLocation(program,"count"),count);
    GLint mode=glGetUniformLocation(program,"mode");
    const char *labels[]={"scene2","peak-ray","luma-hard","luma-soft","oklab-hard"};
    printf("samples=%u explicit_buffer_bytes=%zu\n",count,2*size);
    for (int i=0;i<modes;i++) {
        glUniform1i(mode,i);
        double samples[7];
        for (int j=0;j<8;j++) {
            double start=ms();
            glDispatchCompute((count+127)/128,1,1);
            glMemoryBarrier(GL_BUFFER_UPDATE_BARRIER_BIT | GL_SHADER_STORAGE_BARRIER_BIT);
            glFinish();
            if (j) samples[j-1]=ms()-start;
        }
        qsort(samples,7,sizeof(double),compare);
        printf("%s dispatch_finish_ms min=%.3f median=%.3f max=%.3f\n",
               labels[i],samples[0],samples[3],samples[6]);
        glBindBuffer(GL_SHADER_STORAGE_BUFFER,buffers[1]);
        glGetBufferSubData(GL_SHADER_STORAGE_BUFFER,0,size,dest);
        if (glGetError()!=GL_NO_ERROR) fail("dispatch or readback failed");
        char path[1024];
        if (snprintf(path,sizeof path,"%s/%s-gl.rgba32f",argv[4],labels[i]) >= (int)sizeof path)
            fail("output path too long");
        FILE *out=fopen(path,"wb");
        if (!out || fwrite(dest,1,size,out)!=size || fclose(out)) fail(path);
    }
    free(dest);
    glDeleteBuffers(2,buffers);
    glDeleteProgram(program);
    eglDestroyContext(display,context);
    eglTerminate(display);
    return EXIT_SUCCESS;
}
