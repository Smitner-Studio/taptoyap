// A stand-in for the graphics device that Hyprland asks for, on a machine that has none: its library's headless
// screen says that it has a device, the pictures' memory is a file in memory, and EGL is Mesa's, drawn by the
// processor, without a screen. Loaded before Hyprland's libraries (LD_PRELOAD), and not passed on to what it starts.
//
// Hyprland itself stays as it was built: what it does with windows, keys and focus is its own.
#define _GNU_SOURCE
#include <dlfcn.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <unistd.h>

// In Hyprland itself, and not in a program that starts it, such as `timeout`.
__attribute__((constructor)) static void alone(void) {
  if (dlsym(RTLD_NEXT, "_ZN10Aquamarine16CHeadlessBackend5drmFDEv")) unsetenv("LD_PRELOAD");
}

// The device: a file that opens, and what libdrm would say of it.

// Aquamarine::CHeadlessBackend::drmFD(), of Hyprland's backend library.
int _ZN10Aquamarine16CHeadlessBackend5drmFDEv(void *self) {
  static int fd = -1;
  (void)self;
  if (fd < 0) fd = open("/dev/null", O_RDWR | O_CLOEXEC);
  return fd;
}
int drmIsMaster(int fd) { return (void)fd, 0; }
char *drmGetRenderDeviceNameFromFd(int fd) { return (void)fd, strdup("/dev/null"); }
char *drmGetPrimaryDeviceNameFromFd(int fd) { return (void)fd, strdup("/dev/null"); }
char *drmGetDeviceNameFromFd2(int fd) { return (void)fd, strdup("/dev/null"); }
int drmGetCap(int fd, uint64_t what, uint64_t *value) {
  (void)fd;
  *value = what == 5 ? 3 : 0;  // DRM_CAP_PRIME: buffers go in and out. Nothing else.
  return 0;
}

// The pictures' memory, as libgbm would give it.

struct gbm_bo {
  uint32_t width, height, format;
  int fd;
};
static size_t size_of(struct gbm_bo *bo) { return (size_t)bo->width * 4 * bo->height; }

void *gbm_create_device(int fd) {
  static char device;
  return (void)fd, &device;
}
const char *gbm_device_get_backend_name(void *device) { return (void)device, "memory"; }
int gbm_device_get_fd(void *device) { return (void)device, -1; }
void gbm_device_destroy(void *device) { (void)device; }
struct gbm_bo *gbm_bo_create(void *device, uint32_t width, uint32_t height, uint32_t format, uint32_t flags) {
  struct gbm_bo *bo = calloc(1, sizeof *bo);
  (void)device, (void)flags;
  *bo = (struct gbm_bo){width, height, format, memfd_create("picture", MFD_CLOEXEC)};
  if (bo->fd < 0 || ftruncate(bo->fd, size_of(bo))) abort();
  return bo;
}
struct gbm_bo *gbm_bo_create_with_modifiers(void *device, uint32_t width, uint32_t height, uint32_t format,
                                            const uint64_t *modifiers, unsigned count) {
  (void)modifiers, (void)count;
  return gbm_bo_create(device, width, height, format, 0);
}
struct gbm_bo *gbm_bo_create_with_modifiers2(void *device, uint32_t width, uint32_t height, uint32_t format,
                                             const uint64_t *modifiers, unsigned count, uint32_t flags) {
  (void)modifiers, (void)count;
  return gbm_bo_create(device, width, height, format, flags);
}
uint64_t gbm_bo_get_modifier(struct gbm_bo *bo) { return (void)bo, 0; }
int gbm_bo_get_plane_count(struct gbm_bo *bo) { return (void)bo, 1; }
uint32_t gbm_bo_get_stride_for_plane(struct gbm_bo *bo, int plane) { return (void)plane, bo->width * 4; }
uint32_t gbm_bo_get_offset(struct gbm_bo *bo, int plane) { return (void)bo, (void)plane, 0; }
int gbm_bo_get_fd_for_plane(struct gbm_bo *bo, int plane) { return (void)plane, fcntl(bo->fd, F_DUPFD_CLOEXEC, 3); }
void *gbm_bo_map(struct gbm_bo *bo, uint32_t x, uint32_t y, uint32_t width, uint32_t height, uint32_t flags,
                 uint32_t *stride, void **held) {
  (void)width, (void)height, (void)flags;
  *stride = bo->width * 4;
  *held = mmap(NULL, size_of(bo), PROT_READ | PROT_WRITE, MAP_SHARED, bo->fd, 0);
  return *held == MAP_FAILED ? NULL : (char *)*held + y * (size_t)*stride + x * 4;
}
void gbm_bo_unmap(struct gbm_bo *bo, void *held) { munmap(held, size_of(bo)); }
void gbm_bo_destroy(struct gbm_bo *bo) {
  close(bo->fd);
  free(bo);
}

// EGL: the display has no window system, and a picture made of the memory above is a texture of its own.

typedef void (*call)(void);
static call next(const char *name) {
  static call (*ask)(const char *);
  if (!ask) *(void **)&ask = dlsym(RTLD_NEXT, "eglGetProcAddress");
  return ask(name);
}
static void *gl(const char *name) { return dlsym(RTLD_DEFAULT, name); }

static void *display(unsigned platform, void *native, const int *wants) {
  (void)platform, (void)native, (void)wants;
  void *(*real)(unsigned, void *, const int *) = (void *)next("eglGetPlatformDisplayEXT");
  return real(0x31DD, NULL, NULL);  // EGL_PLATFORM_SURFACELESS_MESA, EGL_DEFAULT_DISPLAY
}

static void *image(void *display, void *context, unsigned from, void *buffer, const int *wants) {
  void *(*real)(void *, void *, unsigned, void *, const int *) = (void *)next("eglCreateImageKHR");
  if (from != 0x3270) return real(display, context, from, buffer, wants);  // EGL_LINUX_DMA_BUF_EXT
  int width = 0, height = 0, was = 0;
  for (const int *w = wants; *w != 0x3038; w += 2) {  // EGL_NONE
    if (w[0] == 0x3057) width = w[1];                 // EGL_WIDTH
    if (w[0] == 0x3056) height = w[1];                // EGL_HEIGHT
  }
  unsigned texture;
  ((void (*)(unsigned, int *))gl("glGetIntegerv"))(0x8069, &was);  // GL_TEXTURE_BINDING_2D
  ((void (*)(int, unsigned *))gl("glGenTextures"))(1, &texture);
  ((void (*)(unsigned, unsigned))gl("glBindTexture"))(0x0DE1, texture);  // GL_TEXTURE_2D
  // GL_RGBA8, one level.
  ((void (*)(unsigned, int, unsigned, int, int))gl("glTexStorage2D"))(0x0DE1, 1, 0x8058, width, height);
  ((void (*)(unsigned, unsigned))gl("glBindTexture"))(0x0DE1, was);
  void *(*here)(void) = (void *(*)(void))gl("eglGetCurrentContext");
  const int kept[] = {0x30D2, 1, 0x3038};                             // EGL_IMAGE_PRESERVED_KHR
  return real(display, here(), 0x30B1, (void *)(uintptr_t)texture, kept);  // EGL_GL_TEXTURE_2D_KHR
}

call eglGetProcAddress(const char *name) {
  if (!strcmp(name, "eglGetPlatformDisplayEXT")) return (call)display;
  if (!strcmp(name, "eglCreateImageKHR")) return (call)image;
  return next(name);
}
