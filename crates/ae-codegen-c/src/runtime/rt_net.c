
// ---- Native TCP (M4.4 first rung) -------------------------------------------
// The same blocking IPv4 TCP layer as the legacy runtime: loopback listeners,
// ephemeral ports, dotted-quad / "localhost" hosts, and ws2_32 loaded by name
// unit: ae_net_tcp_socket ae_net_tcp_addr ae_net_tcp_lib ae_net_tcp_started
#ifdef _WIN32
extern __declspec(dllimport) void * __stdcall LoadLibraryW(const wchar_t *name);
extern __declspec(dllimport) void * __stdcall GetProcAddress(void *module, const char *name);
typedef uintptr_t ae_net_tcp_socket;
#define AE_NET_TCP_BAD ((uintptr_t)~(uintptr_t)0)
typedef struct { int16_t family; uint16_t port; uint32_t addr; char zero[8]; } ae_net_tcp_addr;
static void *ae_net_tcp_lib = NULL;
static int ae_net_tcp_started = 0;
static int (__stdcall *ae_net_tcp_wsa_startup)(uint16_t, void *) = NULL;
static ae_net_tcp_socket (__stdcall *ae_net_tcp_os_socket_fn)(int, int, int) = NULL;
static int (__stdcall *ae_net_tcp_os_setsockopt_fn)(ae_net_tcp_socket, int, int, const void *, int) = NULL;
static int (__stdcall *ae_net_tcp_os_bind_fn)(ae_net_tcp_socket, const void *, int) = NULL;
static int (__stdcall *ae_net_tcp_os_listen_fn)(ae_net_tcp_socket, int) = NULL;
static ae_net_tcp_socket (__stdcall *ae_net_tcp_os_accept_fn)(ae_net_tcp_socket, void *, int *) = NULL;
static int (__stdcall *ae_net_tcp_os_connect_fn)(ae_net_tcp_socket, const void *, int) = NULL;
static int (__stdcall *ae_net_tcp_os_send_fn)(ae_net_tcp_socket, const char *, int, int) = NULL;
static int (__stdcall *ae_net_tcp_os_recv_fn)(ae_net_tcp_socket, char *, int, int) = NULL;
static int (__stdcall *ae_net_tcp_os_close_fn)(ae_net_tcp_socket) = NULL;
static int (__stdcall *ae_net_tcp_os_name_fn)(ae_net_tcp_socket, void *, int *) = NULL;
static int (__stdcall *ae_net_tcp_os_shutdown_fn)(ae_net_tcp_socket, int) = NULL;
static int (__stdcall *ae_net_tcp_os_sendto_fn)(ae_net_tcp_socket, const char *, int, int, const void *, int) = NULL;
static int (__stdcall *ae_net_tcp_os_recvfrom_fn)(ae_net_tcp_socket, char *, int, int, void *, int *) = NULL;
typedef struct { char *h_name; char **h_aliases; int16_t h_addrtype; int16_t h_length; char **h_addr_list; } ae_net_hostent;
static ae_net_hostent *(__stdcall *ae_net_tcp_os_gethostbyname_fn)(const char *) = NULL;
static int (__stdcall *ae_net_tcp_os_ioctl_fn)(ae_net_tcp_socket, long, unsigned long *) = NULL;
static int (__stdcall *ae_net_tcp_os_select_fn)(int, void *, void *, void *, const void *) = NULL;
static int (__stdcall *ae_net_tcp_last_error_fn)(void) = NULL;
#else
#include <sys/socket.h>
#include <netinet/in.h>
#include <arpa/inet.h>
#include <sys/time.h>
#include <netdb.h>
#include <unistd.h>
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <sys/ioctl.h>
#include <sys/epoll.h>
// glibc hides the reentrant resolver behind feature macros under -std=c11;
// the prototype below is the documented one, so the call stays prototyped.
extern int gethostbyname_r(const char *name, struct hostent *ret, char *buf, size_t buflen, struct hostent **result, int *h_errnop);
typedef int ae_net_tcp_socket;
#define AE_NET_TCP_BAD (-1)
typedef struct sockaddr_in ae_net_tcp_addr;
#endif
// unit: -
static _Noreturn void ae_net_tcp_fail(const char *what, long code, size_t line, size_t column) {
    char message[160];
    const int length = snprintf(message, sizeof message, "%s failed (status %ld)", what, code);
    if (length < 0) ae_fail_at(what, line, column);
    ae_fail_at(message, line, column);
}
static void ae_net_tcp_startup(size_t line, size_t column) {
    (void)line; (void)column;
#ifdef _WIN32
    if (ae_net_tcp_started) return;
    ae_net_tcp_lib = LoadLibraryW(L"ws2_32.dll");
    if (!ae_net_tcp_lib) ae_fail_at("tcp: ws2_32.dll unavailable", line, column);
#define AE_NET_RESOLVE(fn, name) do { *(void **)(&ae_net_tcp_##fn) = GetProcAddress(ae_net_tcp_lib, name); if (!ae_net_tcp_##fn) ae_fail_at("tcp: ws2_32.dll is missing " name, line, column); } while (0)
    AE_NET_RESOLVE(wsa_startup, "WSAStartup");
    AE_NET_RESOLVE(os_socket_fn, "socket");
    AE_NET_RESOLVE(os_setsockopt_fn, "setsockopt");
    AE_NET_RESOLVE(os_bind_fn, "bind");
    AE_NET_RESOLVE(os_listen_fn, "listen");
    AE_NET_RESOLVE(os_accept_fn, "accept");
    AE_NET_RESOLVE(os_connect_fn, "connect");
    AE_NET_RESOLVE(os_send_fn, "send");
    AE_NET_RESOLVE(os_recv_fn, "recv");
    AE_NET_RESOLVE(os_close_fn, "closesocket");
    AE_NET_RESOLVE(os_name_fn, "getsockname");
    AE_NET_RESOLVE(os_shutdown_fn, "shutdown");
    AE_NET_RESOLVE(os_sendto_fn, "sendto");
    AE_NET_RESOLVE(os_recvfrom_fn, "recvfrom");
    AE_NET_RESOLVE(os_gethostbyname_fn, "gethostbyname");
    AE_NET_RESOLVE(os_ioctl_fn, "ioctlsocket");
    AE_NET_RESOLVE(os_select_fn, "select");
    AE_NET_RESOLVE(last_error_fn, "WSAGetLastError");
#undef AE_NET_RESOLVE
    unsigned char wsa_data[512];
    memset(wsa_data, 0, sizeof wsa_data);
    if (ae_net_tcp_wsa_startup(0x0202, wsa_data) != 0) ae_fail_at("tcp: WSAStartup failed", line, column);
    ae_net_tcp_started = 1;
#endif
}
static long ae_net_tcp_last_error(void) {
#ifdef _WIN32
    return ae_net_tcp_last_error_fn ? (long)ae_net_tcp_last_error_fn() : 0;
#else
    return (long)errno;
#endif
}
static ae_net_tcp_socket ae_net_tcp_os_socket_kind(int kind, size_t line, size_t column) {
    ae_net_tcp_startup(line, column);
#ifdef _WIN32
    return ae_net_tcp_os_socket_fn(2, kind, 0);
#else
    return socket(AF_INET, kind, 0);
#endif
}
static ae_net_tcp_socket ae_net_tcp_os_socket(size_t line, size_t column) {
    return ae_net_tcp_os_socket_kind(1, line, column);
}
static int ae_net_tcp_os_bind(ae_net_tcp_socket fd, uint32_t addr_host_order, uint16_t port) {
    ae_net_tcp_addr address;
    memset(&address, 0, sizeof address);
#ifdef _WIN32
    address.family = 2;
    address.port = (uint16_t)((port >> 8) | (port << 8));
    address.addr = (uint32_t)(((addr_host_order & 0x000000ffu) << 24) | ((addr_host_order & 0x0000ff00u) << 8) | ((addr_host_order & 0x00ff0000u) >> 8) | ((addr_host_order & 0xff000000u) >> 24));
    return ae_net_tcp_os_bind_fn(fd, &address, (int)sizeof address);
#else
    address.sin_family = AF_INET;
    address.sin_port = htons(port);
    address.sin_addr.s_addr = htonl(addr_host_order);
    return bind(fd, (const struct sockaddr *)&address, sizeof address);
#endif
}
static int ae_net_tcp_os_reuse(ae_net_tcp_socket fd) {
#ifdef _WIN32
    int one = 1;
    return ae_net_tcp_os_setsockopt_fn(fd, 0xffff, 0x0004, &one, (int)sizeof one);
#else
    int one = 1;
    return setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &one, sizeof one);
#endif
}
static int ae_net_tcp_os_listen(ae_net_tcp_socket fd) {
#ifdef _WIN32
    return ae_net_tcp_os_listen_fn(fd, 16);
#else
    return listen(fd, 16);
#endif
}
static ae_net_tcp_socket ae_net_tcp_os_accept(ae_net_tcp_socket fd) {
#ifdef _WIN32
    return ae_net_tcp_os_accept_fn(fd, NULL, NULL);
#else
    return accept(fd, NULL, NULL);
#endif
}
static int ae_net_tcp_os_connect(ae_net_tcp_socket fd, uint32_t addr_host_order, uint16_t port) {
    ae_net_tcp_addr address;
    memset(&address, 0, sizeof address);
#ifdef _WIN32
    address.family = 2;
    address.port = (uint16_t)((port >> 8) | (port << 8));
    address.addr = (uint32_t)(((addr_host_order & 0x000000ffu) << 24) | ((addr_host_order & 0x0000ff00u) << 8) | ((addr_host_order & 0x00ff0000u) >> 8) | ((addr_host_order & 0xff000000u) >> 24));
    return ae_net_tcp_os_connect_fn(fd, &address, (int)sizeof address);
#else
    address.sin_family = AF_INET;
    address.sin_port = htons(port);
    address.sin_addr.s_addr = htonl(addr_host_order);
    return connect(fd, (const struct sockaddr *)&address, sizeof address);
#endif
}
static int64_t ae_net_tcp_os_send(ae_net_tcp_socket fd, const char *data, int64_t length) {
#ifdef _WIN32
    return (int64_t)ae_net_tcp_os_send_fn(fd, data, (int)length, 0);
#else
    return (int64_t)send(fd, data, (size_t)length, 0);
#endif
}
static int64_t ae_net_tcp_os_recv(ae_net_tcp_socket fd, char *data, int64_t length) {
#ifdef _WIN32
    return (int64_t)ae_net_tcp_os_recv_fn(fd, data, (int)length, 0);
#else
    return (int64_t)recv(fd, data, (size_t)length, 0);
#endif
}
static int ae_net_tcp_os_close(ae_net_tcp_socket fd) {
#ifdef _WIN32
    return ae_net_tcp_os_close_fn(fd);
#else
    return close(fd);
#endif
}
static uint16_t ae_net_tcp_os_port(ae_net_tcp_socket fd) {
    ae_net_tcp_addr address;
    memset(&address, 0, sizeof address);
#ifdef _WIN32
    int length = (int)sizeof address;
    if (ae_net_tcp_os_name_fn(fd, &address, &length) != 0) return 0;
    return (uint16_t)(((address.port & 0x00ffu) << 8) | ((address.port & 0xff00u) >> 8));
#else
    socklen_t length = sizeof address;
    if (getsockname(fd, (struct sockaddr *)&address, &length) != 0) return 0;
    return ntohs(address.sin_port);
#endif
}
static uint32_t ae_net_tcp_resolve_host(ae_str host, size_t line, size_t column) {
    if (host.len == 9 && memcmp(host.ptr, "localhost", 9) == 0) return 0x7f000001u;
    bool numeric = host.len > 0;
    for (int64_t at = 0; at < host.len && numeric; at++) {
        const char character = host.ptr[at];
        if (!((character >= '0' && character <= '9') || character == '.')) numeric = false;
    }
    if (numeric) {
        uint32_t parts[4] = { 0, 0, 0, 0 };
        int64_t index = 0;
        for (int64_t at = 0; at < host.len; at++) {
            const char character = host.ptr[at];
            if (character == '.') {
                index++;
                if (index > 3) ae_fail_at("host must be a dotted-quad IPv4 address or a resolvable name", line, column);
            } else {
                parts[index] = parts[index] * 10 + (uint32_t)(character - '0');
                if (parts[index] > 255) ae_fail_at("IPv4 octet out of range", line, column);
            }
        }
        if (index != 3) ae_fail_at("host must be a dotted-quad IPv4 address or a resolvable name", line, column);
        return (parts[0] << 24) | (parts[1] << 16) | (parts[2] << 8) | parts[3];
    }
    char name[256];
    if (host.len < 0 || host.len >= (int64_t)sizeof name) ae_fail_at("host name is too long", line, column);
    memcpy(name, host.ptr, (size_t)host.len);
    name[host.len] = 0;
    ae_net_tcp_startup(line, column);
    const unsigned char *raw = NULL;
#ifdef _WIN32
    const ae_net_hostent *entry = ae_net_tcp_os_gethostbyname_fn(name);
    if (entry && entry->h_length == 4 && entry->h_addr_list && entry->h_addr_list[0]) raw = (const unsigned char *)entry->h_addr_list[0];
#else
    struct hostent storage;
    struct hostent *entry = NULL;
    char scratch[1024];
    int herr = 0;
    if (gethostbyname_r(name, &storage, scratch, sizeof scratch, &entry, &herr) == 0
        && entry && entry->h_length == 4 && entry->h_addr_list && entry->h_addr_list[0]) {
        raw = (const unsigned char *)entry->h_addr_list[0];
    }
#endif
    if (!raw) {
        char message[300];
        const int length = snprintf(message, sizeof message, "cannot resolve host '%.*s'", (int)(host.len < 200 ? host.len : 200), host.ptr);
        if (length < 0) ae_fail_at("cannot resolve host", line, column);
        ae_fail_at(message, line, column);
    }
    return ((uint32_t)raw[0] << 24) | ((uint32_t)raw[1] << 16) | ((uint32_t)raw[2] << 8) | raw[3];
}
static inline int64_t ae_net_tcp_listen(int64_t port, size_t line, size_t column) {
    if (port < 0 || port > 65535) ae_fail_at("tcp_listen expects a port in 0..65535", line, column);
    const ae_net_tcp_socket fd = ae_net_tcp_os_socket(line, column);
    if (fd == AE_NET_TCP_BAD) ae_net_tcp_fail("tcp_listen", ae_net_tcp_last_error(), line, column);
    if (ae_net_tcp_os_reuse(fd) != 0) { (void)ae_net_tcp_os_close(fd); ae_net_tcp_fail("tcp_listen", ae_net_tcp_last_error(), line, column); }
    if (ae_net_tcp_os_bind(fd, 0x7f000001u, (uint16_t)port) != 0) { (void)ae_net_tcp_os_close(fd); ae_net_tcp_fail("tcp_listen bind", ae_net_tcp_last_error(), line, column); }
    if (ae_net_tcp_os_listen(fd) != 0) { (void)ae_net_tcp_os_close(fd); ae_net_tcp_fail("tcp_listen", ae_net_tcp_last_error(), line, column); }
    return (int64_t)fd;
}
static inline int64_t ae_net_tcp_accept(int64_t handle, size_t line, size_t column) {
    if (handle == 0) ae_fail_at("tcp_accept on a closed handle", line, column);
    const ae_net_tcp_socket fd = ae_net_tcp_os_accept((ae_net_tcp_socket)(intptr_t)handle);
    if (fd == AE_NET_TCP_BAD) ae_net_tcp_fail("tcp_accept", ae_net_tcp_last_error(), line, column);
    return (int64_t)fd;
}
static inline int64_t ae_net_tcp_connect(ae_str host, int64_t port, size_t line, size_t column) {
    if (port < 1 || port > 65535) ae_fail_at("tcp_connect expects a port in 1..65535", line, column);
    const uint32_t addr = ae_net_tcp_resolve_host(host, line, column);
    const ae_net_tcp_socket fd = ae_net_tcp_os_socket(line, column);
    if (fd == AE_NET_TCP_BAD) ae_net_tcp_fail("tcp_connect", ae_net_tcp_last_error(), line, column);
    if (ae_net_tcp_os_connect(fd, addr, (uint16_t)port) != 0) { (void)ae_net_tcp_os_close(fd); ae_net_tcp_fail("tcp_connect", ae_net_tcp_last_error(), line, column); }
    return (int64_t)fd;
}
static inline int64_t ae_net_tcp_send(int64_t handle, ae_str data, size_t line, size_t column) {
    if (handle == 0) ae_fail_at("tcp_send on a closed handle", line, column);
    const ae_net_tcp_socket fd = (ae_net_tcp_socket)(intptr_t)handle;
    int64_t sent = 0;
    while (sent < data.len) {
        int64_t chunk = data.len - sent;
        if (chunk > 0x7fffffff) chunk = 0x7fffffff;
        const int64_t written = ae_net_tcp_os_send(fd, data.ptr + sent, chunk);
        if (written <= 0) ae_net_tcp_fail("tcp_send", ae_net_tcp_last_error(), line, column);
        sent += written;
    }
    return sent;
}
static inline ae_str ae_net_tcp_recv(int64_t handle, int64_t limit, size_t line, size_t column) {
    if (handle == 0) ae_fail_at("tcp_recv on a closed handle", line, column);
    if (limit < 1 || limit > 1048576) ae_fail_at("tcp_recv expects a limit in 1..1048576", line, column);
    char *buffer = (char *)malloc((size_t)limit + 1);
    if (!buffer) ae_trap("out of memory");
    const int64_t got = ae_net_tcp_os_recv((ae_net_tcp_socket)(intptr_t)handle, buffer, limit);
    if (got < 0) { free(buffer); ae_net_tcp_fail("tcp_recv", ae_net_tcp_last_error(), line, column); }
    buffer[got] = 0;
    return ae_str_from_parts(buffer, got, true);
}
static inline ae_str ae_net_tcp_recv_exact(int64_t handle, int64_t want, size_t line, size_t column) {
    if (handle == 0) ae_fail_at("tcp_recv_exact on a closed handle", line, column);
    if (want < 1 || want > 1048576) ae_fail_at("tcp_recv_exact expects a limit in 1..1048576", line, column);
    char *buffer = (char *)malloc((size_t)want + 1);
    if (!buffer) ae_trap("out of memory");
    const ae_net_tcp_socket fd = (ae_net_tcp_socket)(intptr_t)handle;
    int64_t got = 0;
    while (got < want) {
        const int64_t n = ae_net_tcp_os_recv(fd, buffer + got, want - got);
        if (n < 0) { free(buffer); ae_net_tcp_fail("tcp_recv_exact", ae_net_tcp_last_error(), line, column); }
        if (n == 0) break;
        got += n;
    }
    buffer[got] = 0;
    return ae_str_from_parts(buffer, got, true);
}
static inline void ae_net_tcp_os_timeout(ae_net_tcp_socket fd, int64_t ms) {
#ifdef _WIN32
    unsigned long timeout_ms = (unsigned long)ms;
    (void)ae_net_tcp_os_setsockopt_fn(fd, 0xffff, 0x1006, &timeout_ms, (int)sizeof timeout_ms);
#else
    struct timeval tv;
    tv.tv_sec = (time_t)(ms / 1000);
    tv.tv_usec = (suseconds_t)((ms % 1000) * 1000);
    (void)setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, sizeof tv);
#endif
}
static inline bool ae_net_tcp_os_timed_out(long code) {
#ifdef _WIN32
    return code == 10060 || code == 10035;
#else
    return code == EAGAIN || code == EWOULDBLOCK;
#endif
}
static inline int ae_net_tcp_os_set_nonblocking(ae_net_tcp_socket fd, bool on) {
#ifdef _WIN32
    unsigned long mode = on ? 1UL : 0UL;
    return ae_net_tcp_os_ioctl_fn(fd, 0x8004667eL, &mode);
#else
    int flags = fcntl(fd, F_GETFL, 0);
    if (flags < 0) return -1;
    if (on) flags |= O_NONBLOCK; else flags &= ~O_NONBLOCK;
    return fcntl(fd, F_SETFL, flags);
#endif
}
static inline int ae_net_tcp_os_wait_read(ae_net_tcp_socket fd, int64_t ms, size_t line, size_t column) {
#ifdef _WIN32
    struct { unsigned count; ae_net_tcp_socket fd[1]; } set;
    set.count = 1;
    set.fd[0] = fd;
    struct { long seconds; long micros; } tv;
    tv.seconds = (long)(ms / 1000);
    tv.micros = (long)((ms % 1000) * 1000);
    (void)line; (void)column;
    return ae_net_tcp_os_select_fn(0, &set, NULL, NULL, &tv);
#else
    // M4.4.02: the Linux readiness path is a real epoll event loop, not a
    // one-shot poll. Each wait creates its own epoll instance, arms interest
    // with EPOLL_CTL_ADD under the level-triggered EPOLLIN flag, and waits
    // with epoll_wait; the instance is closed on every return path, so a
    // thread that waits holds no process-lifetime descriptor. A drain loop
    // (wait -> try_recv until "would block" -> wait again) keeps receiving:
    // the next wait arms fresh interest, and a would-block round does not
    // consume the next socket's readiness.
    const int epfd = epoll_create1(0);
    if (epfd < 0) ae_net_tcp_fail("tcp_wait_read", errno, line, column);
    struct epoll_event event;
    memset(&event, 0, sizeof event);
    event.events = EPOLLIN; /* level-triggered: readable while data remains */
    event.data.fd = fd;
    if (epoll_ctl(epfd, EPOLL_CTL_ADD, fd, &event) != 0) {
        const int code = errno;
        (void)close(epfd);
        ae_net_tcp_fail("tcp_wait_read", code, line, column);
    }
    // Only this fd's readiness counts: other sockets registered by the same
    // thread may be ready at the same time, and reporting their readiness
    // as this socket's would let a drain loop read would-block and spin.
    // Keep waiting until this fd is ready or the budget expires; foreign
    // ready events stay queued for their owners.
    int outcome = 0;
    struct timespec start = { 0, 0 };
    (void)timespec_get(&start, TIME_UTC);
    for (;;) {
        struct timespec now = start;
        (void)timespec_get(&now, TIME_UTC);
        int64_t elapsed = (int64_t)(now.tv_sec - start.tv_sec) * 1000 + (now.tv_nsec - start.tv_nsec) / 1000000;
        int64_t remaining = ms - elapsed;
        if (remaining < 0) remaining = 0;
        struct epoll_event ready[8];
        const int n = epoll_wait(epfd, ready, 8, (int)remaining);
        if (n < 0) {
            if (errno == EINTR) continue;
            const int code = errno;
            (void)close(epfd);
            ae_net_tcp_fail("tcp_wait_read", code, line, column);
        }
        if (n == 0) break;
        int matched = 0;
        for (int at = 0; at < n; at++) {
            if (ready[at].data.fd == fd) { matched = 1; break; }
        }
        if (matched) { outcome = 1; break; }
        if (remaining == 0) break;
    }
    (void)close(epfd);
    return outcome;
#endif
}
static inline bool ae_net_tcp_accept_timeout(int64_t handle, int64_t ms, int64_t *out, size_t line, size_t column) {
    if (handle == 0) ae_fail_at("tcp_accept_timeout on a closed handle", line, column);
    if (ms < 1 || ms > 3600000) ae_fail_at("tcp_accept_timeout expects a deadline in 1..3600000 ms", line, column);
    const ae_net_tcp_socket fd = (ae_net_tcp_socket)(intptr_t)handle;
    const int ready = ae_net_tcp_os_wait_read(fd, ms, line, column);
    if (ready < 0) ae_net_tcp_fail("tcp_accept_timeout", ae_net_tcp_last_error(), line, column);
    if (ready == 0) return false;
    const ae_net_tcp_socket conn = ae_net_tcp_os_accept(fd);
    if (conn == AE_NET_TCP_BAD) ae_net_tcp_fail("tcp_accept_timeout", ae_net_tcp_last_error(), line, column);
    *out = (int64_t)conn;
    return true;
}
static inline int64_t ae_net_tcp_set_nonblocking(int64_t handle, bool on, size_t line, size_t column) {
    if (handle == 0) ae_fail_at("tcp_set_nonblocking on a closed handle", line, column);
    if (ae_net_tcp_os_set_nonblocking((ae_net_tcp_socket)(intptr_t)handle, on) != 0) {
        ae_net_tcp_fail("tcp_set_nonblocking", ae_net_tcp_last_error(), line, column);
    }
    return 0;
}
static inline bool ae_net_tcp_wait_read(int64_t handle, int64_t ms, size_t line, size_t column) {
    if (handle == 0) ae_fail_at("tcp_wait_read on a closed handle", line, column);
    if (ms < 0 || ms > 3600000) ae_fail_at("tcp_wait_read expects a budget in 0..3600000 ms", line, column);
    const int ready = ae_net_tcp_os_wait_read((ae_net_tcp_socket)(intptr_t)handle, ms, line, column);
    if (ready < 0) ae_net_tcp_fail("tcp_wait_read", ae_net_tcp_last_error(), line, column);
    return ready > 0;
}
static inline ae_read_result ae_net_tcp_try_recv(int64_t handle, int64_t limit, size_t line, size_t column) {
    if (handle == 0) ae_fail_at("tcp_try_recv on a closed handle", line, column);
    if (limit < 1 || limit > 1048576) ae_fail_at("tcp_try_recv expects a limit in 1..1048576", line, column);
    char *buffer = (char *)malloc((size_t)limit + 1);
    if (!buffer) ae_trap("out of memory");
    const int64_t got = ae_net_tcp_os_recv((ae_net_tcp_socket)(intptr_t)handle, buffer, limit);
    ae_read_result out;
    out.status = 1;
    out.text = ae_str_from_parts("", 0, false);
    out.error = ae_str_from_parts("", 0, false);
    if (got < 0) {
        const long code = ae_net_tcp_last_error();
        free(buffer);
        if (ae_net_tcp_os_timed_out(code)) {
            out.error = ae_str_from_parts("would block", 11, false);
            return out;
        }
        ae_net_tcp_fail("tcp_try_recv", code, line, column);
    }
    buffer[got] = 0;
    out.status = 0;
    out.text = ae_str_from_parts(buffer, got, true);
    return out;
}
static inline ae_read_result ae_net_tcp_recv_timeout(int64_t handle, int64_t limit, int64_t ms, size_t line, size_t column) {
    if (handle == 0) ae_fail_at("tcp_recv_timeout on a closed handle", line, column);
    if (limit < 1 || limit > 1048576) ae_fail_at("tcp_recv_timeout expects a limit in 1..1048576", line, column);
    if (ms < 1 || ms > 3600000) ae_fail_at("tcp_recv_timeout expects a deadline in 1..3600000 ms", line, column);
    const ae_net_tcp_socket fd = (ae_net_tcp_socket)(intptr_t)handle;
    ae_net_tcp_os_timeout(fd, ms);
    char *buffer = (char *)malloc((size_t)limit + 1);
    if (!buffer) ae_trap("out of memory");
    const int64_t got = ae_net_tcp_os_recv(fd, buffer, limit);
    const long code = got < 0 ? ae_net_tcp_last_error() : 0;
    ae_net_tcp_os_timeout(fd, 0);
    ae_read_result out;
    out.status = 1;
    out.text = ae_str_from_parts("", 0, false);
    out.error = ae_str_from_parts("", 0, false);
    if (got < 0) {
        free(buffer);
        if (ae_net_tcp_os_timed_out(code)) {
            out.error = ae_str_from_parts("timed out", 9, false);
            return out;
        }
        ae_net_tcp_fail("tcp_recv_timeout", code, line, column);
    }
    buffer[got] = 0;
    out.status = 0;
    out.text = ae_str_from_parts(buffer, got, true);
    return out;
}
static inline int ae_net_tcp_os_shutdown_write(ae_net_tcp_socket fd) {
#ifdef _WIN32
    return ae_net_tcp_os_shutdown_fn(fd, 1);
#else
    return shutdown(fd, SHUT_WR);
#endif
}
static inline int64_t ae_net_tcp_shutdown_write(int64_t handle, size_t line, size_t column) {
    if (handle == 0) ae_fail_at("tcp_shutdown_write on a closed handle", line, column);
    if (ae_net_tcp_os_shutdown_write((ae_net_tcp_socket)(intptr_t)handle) != 0) {
        ae_net_tcp_fail("tcp_shutdown_write", ae_net_tcp_last_error(), line, column);
    }
    return 0;
}
static inline int64_t ae_net_tcp_close(int64_t handle, size_t line, size_t column) {
    if (handle == 0) return 0;
    if (ae_net_tcp_os_close((ae_net_tcp_socket)(intptr_t)handle) != 0) {
        ae_net_tcp_fail("tcp_close", ae_net_tcp_last_error(), line, column);
    }
    return 0;
}
static inline int64_t ae_net_tcp_port(int64_t handle, size_t line, size_t column) {
    if (handle == 0) ae_fail_at("tcp_port on a closed handle", line, column);
    const uint16_t port = ae_net_tcp_os_port((ae_net_tcp_socket)(intptr_t)handle);
    if (port == 0) ae_net_tcp_fail("tcp_port", ae_net_tcp_last_error(), line, column);
    return (int64_t)port;
}
// Bytes already readable in the socket's receive queue (FIONREAD). This is
// the language-visible half of the M4.4.07 backpressure bound: a slow reader
// can ask how much is queued before draining, and the answer returns to zero
// once the queue is drained.
static inline int64_t ae_net_tcp_recv_queued(int64_t handle, size_t line, size_t column) {
    if (handle == 0) ae_fail_at("tcp_recv_queued on a closed handle", line, column);
    const ae_net_tcp_socket fd = (ae_net_tcp_socket)(intptr_t)handle;
#ifdef _WIN32
    unsigned long available = 0;
    if (ae_net_tcp_os_ioctl_fn(fd, 0x4004667fL /* FIONREAD */, &available) != 0) {
        ae_net_tcp_fail("tcp_recv_queued", ae_net_tcp_last_error(), line, column);
    }
    return (int64_t)available;
#else
    int available = 0;
    if (ioctl(fd, FIONREAD, &available) != 0) {
        ae_net_tcp_fail("tcp_recv_queued", errno, line, column);
    }
    return (int64_t)available;
#endif
}
// TLS client sessions. Linux loads OpenSSL at run time (no link flag);
// Windows loads SChannel from secur32.dll. A missing provider fails closed.
typedef struct ae_tls_slot {
    void *ssl;
    void *ctx;
    int fd;
    int used;
#ifdef _WIN32
    // SChannel handles are two pointer-sized words; uintptr_t keeps the
    // storage aligned for the casts the SSPI calls take.
    uintptr_t cred[2];
    uintptr_t ctxt[2];
    int have_cred;
    int have_ctxt;
    unsigned long header_size;
    unsigned long trailer_size;
    unsigned long max_message;
    unsigned char *in;
    unsigned long in_len;
    unsigned long in_cap;
    unsigned char *pending;
    unsigned long pending_len;
    unsigned long pending_pos;
    unsigned long pending_cap;
#endif
} ae_tls_slot;

#define AE_TLS_MAX_SLOTS 64
#if defined(__GNUC__) || defined(__clang__)
#define AE_TLS_UNUSED __attribute__((unused))
#else
#define AE_TLS_UNUSED
#endif
static ae_tls_slot ae_tls_slots[AE_TLS_MAX_SLOTS] AE_TLS_UNUSED;

#ifndef _WIN32
#include <dlfcn.h>

typedef struct ae_tls_api {
    void *ssl_lib;
    void *crypto_lib;
    void *(*tls_client_method)(void);
    void *(*ssl_ctx_new)(void *);
    void (*ssl_ctx_free)(void *);
    int (*ssl_ctx_set_default_verify_paths)(void *);
    void (*ssl_ctx_set_verify)(void *, int, void *);
    void *(*ssl_new)(void *);
    void (*ssl_free)(void *);
    int (*ssl_set_fd)(void *, int);
    int (*ssl_connect)(void *);
    int (*ssl_write)(void *, const void *, int);
    int (*ssl_read)(void *, void *, int);
    int (*ssl_pending)(const void *);
    int (*ssl_get_error)(const void *, int);
    long (*ssl_get_verify_result)(const void *);
    void *(*ssl_get0_param)(void *);
    int (*ssl_set1_host)(void *, const char *);
    int (*x509_verify_param_set1_ip_asc)(void *, const char *);
    int (*ssl_shutdown)(void *);
    int (*ssl_ctrl)(void *, int, long, void *);
    unsigned long (*err_get_error)(void);
    char *(*err_error_string_n)(unsigned long, char *, size_t);
} ae_tls_api;

static ae_tls_api ae_tls AE_TLS_UNUSED;
static int ae_tls_state AE_TLS_UNUSED = 0;

static int ae_tls_load(void) {
    if (ae_tls_state != 0) return ae_tls_state == 1;
    ae_tls_state = 2;
    ae_tls.ssl_lib = dlopen("libssl.so.3", RTLD_NOW);
    if (!ae_tls.ssl_lib) ae_tls.ssl_lib = dlopen("libssl.so", RTLD_NOW);
    if (!ae_tls.ssl_lib) return 0;
    ae_tls.crypto_lib = dlopen("libcrypto.so.3", RTLD_NOW);
    if (!ae_tls.crypto_lib) ae_tls.crypto_lib = dlopen("libcrypto.so", RTLD_NOW);
    if (!ae_tls.crypto_lib) return 0;
#define AE_TLS_RESOLVE(field, library, symbol) do { \
        void *resolved = dlsym(ae_tls.library, symbol); \
        if (!resolved) return 0; \
        memcpy(&ae_tls.field, &resolved, sizeof resolved); \
    } while (0)
    AE_TLS_RESOLVE(tls_client_method, ssl_lib, "TLS_client_method");
    AE_TLS_RESOLVE(ssl_ctx_new, ssl_lib, "SSL_CTX_new");
    AE_TLS_RESOLVE(ssl_ctx_free, ssl_lib, "SSL_CTX_free");
    AE_TLS_RESOLVE(ssl_ctx_set_default_verify_paths, ssl_lib, "SSL_CTX_set_default_verify_paths");
    AE_TLS_RESOLVE(ssl_ctx_set_verify, ssl_lib, "SSL_CTX_set_verify");
    AE_TLS_RESOLVE(ssl_new, ssl_lib, "SSL_new");
    AE_TLS_RESOLVE(ssl_free, ssl_lib, "SSL_free");
    AE_TLS_RESOLVE(ssl_set_fd, ssl_lib, "SSL_set_fd");
    AE_TLS_RESOLVE(ssl_connect, ssl_lib, "SSL_connect");
    AE_TLS_RESOLVE(ssl_write, ssl_lib, "SSL_write");
    AE_TLS_RESOLVE(ssl_read, ssl_lib, "SSL_read");
    AE_TLS_RESOLVE(ssl_pending, ssl_lib, "SSL_pending");
    AE_TLS_RESOLVE(ssl_get_error, ssl_lib, "SSL_get_error");
    AE_TLS_RESOLVE(ssl_get_verify_result, ssl_lib, "SSL_get_verify_result");
    AE_TLS_RESOLVE(ssl_get0_param, ssl_lib, "SSL_get0_param");
    AE_TLS_RESOLVE(ssl_set1_host, ssl_lib, "SSL_set1_host");
    AE_TLS_RESOLVE(x509_verify_param_set1_ip_asc, crypto_lib, "X509_VERIFY_PARAM_set1_ip_asc");
    AE_TLS_RESOLVE(ssl_shutdown, ssl_lib, "SSL_shutdown");
    AE_TLS_RESOLVE(ssl_ctrl, ssl_lib, "SSL_ctrl");
    AE_TLS_RESOLVE(err_get_error, crypto_lib, "ERR_get_error");
    AE_TLS_RESOLVE(err_error_string_n, crypto_lib, "ERR_error_string_n");
#undef AE_TLS_RESOLVE
    ae_tls_state = 1;
    return 1;
}

static void ae_tls_last_error(char *out, size_t size) {
    const unsigned long code = ae_tls.err_get_error();
    if (code == 0) { snprintf(out, size, "no OpenSSL error recorded"); return; }
    ae_tls.err_error_string_n(code, out, size);
}
#endif

static int ae_tls_slot_of(int64_t handle) {
    if (handle < 1 || handle > AE_TLS_MAX_SLOTS) return -1;
    if (!ae_tls_slots[handle - 1].used) return -1;
    return (int)(handle - 1);
}

#ifdef _WIN32
// SChannel client. The runtime declares Windows entry points instead of
// including windows.h, so the SSPI types and constants this file needs are
// spelled out here; secur32.dll is loaded by name like ws2_32.dll.
typedef struct ae_sec_handle {
    uintptr_t lower;
    uintptr_t upper;
} ae_sec_handle;

typedef struct ae_sec_buffer {
    unsigned long cb_buffer;
    unsigned long buffer_type;
    void *pv_buffer;
} ae_sec_buffer;

typedef struct ae_sec_buffer_desc {
    unsigned long version;
    unsigned long count;
    ae_sec_buffer *buffers;
} ae_sec_buffer_desc;

typedef struct ae_sec_stream_sizes {
    unsigned long header;
    unsigned long trailer;
    unsigned long maximum_message;
    unsigned long buffers;
    unsigned long block_size;
} ae_sec_stream_sizes;

#define AE_SEC_E_OK 0L
#define AE_SEC_I_CONTINUE_NEEDED 0x00090312L
#define AE_SEC_I_INCOMPLETE_CREDENTIALS 0x0009031DL
#define AE_SEC_I_CONTEXT_EXPIRED 0x00090317L
#define AE_SEC_I_RENEGOTIATE 0x00090321L
#define AE_SEC_E_INCOMPLETE_MESSAGE ((long)0x80090318)
#define AE_SECPKG_CRED_OUTBOUND 2UL
#define AE_SECBUFFER_VERSION 0UL
#define AE_SECBUFFER_EMPTY 0UL
#define AE_SECBUFFER_DATA 1UL
#define AE_SECBUFFER_TOKEN 2UL
#define AE_SECBUFFER_EXTRA 5UL
#define AE_SECBUFFER_STREAM_TRAILER 6UL
#define AE_SECBUFFER_STREAM_HEADER 7UL
#define AE_SECPKG_ATTR_STREAM_SIZES 4UL
#define AE_ISC_FLAGS (0x00000004UL | 0x00000008UL | 0x00000010UL | 0x00000100UL | 0x00004000UL | 0x00008000UL)

typedef long (__stdcall *ae_acquire_credentials_fn)(wchar_t *, wchar_t *, unsigned long, void *, void *, void *, void *, ae_sec_handle *, void *);
typedef long (__stdcall *ae_initialize_context_fn)(ae_sec_handle *, ae_sec_handle *, wchar_t *, unsigned long, unsigned long, unsigned long, ae_sec_buffer_desc *, unsigned long, ae_sec_handle *, ae_sec_buffer_desc *, unsigned long *, void *);
typedef long (__stdcall *ae_query_context_attributes_fn)(ae_sec_handle *, unsigned long, void *);
typedef long (__stdcall *ae_encrypt_message_fn)(ae_sec_handle *, unsigned long, ae_sec_buffer_desc *, unsigned long);
typedef long (__stdcall *ae_decrypt_message_fn)(ae_sec_handle *, ae_sec_buffer_desc *, unsigned long, unsigned long *);
typedef long (__stdcall *ae_free_context_buffer_fn)(void *);
typedef long (__stdcall *ae_delete_security_context_fn)(ae_sec_handle *);
typedef long (__stdcall *ae_free_credentials_handle_fn)(ae_sec_handle *);

typedef struct ae_cert_enhkey_usage {
    unsigned long c_usage;
    char **usage;
} ae_cert_enhkey_usage;

typedef struct ae_cert_usage_match {
    unsigned long dw_type;
    ae_cert_enhkey_usage usage;
} ae_cert_usage_match;

typedef struct ae_cert_chain_para {
    unsigned long cb_size;
    ae_cert_usage_match requested_usage;
} ae_cert_chain_para;

typedef struct ae_cert_policy_ssl {
    unsigned long cb_size;
    unsigned long flags;
    unsigned long subject_index;
    unsigned long application_type;
    wchar_t *server_name;
} ae_cert_policy_ssl;

typedef struct ae_cert_policy_para {
    unsigned long cb_size;
    unsigned long flags;
    void *extra;
} ae_cert_policy_para;

typedef struct ae_cert_policy_status {
    unsigned long cb_size;
    unsigned long error;
    long chain_index;
    long element_index;
    void *extra;
} ae_cert_policy_status;

typedef long (__stdcall *ae_cert_get_chain_fn)(void *, void *, void *, void *, ae_cert_chain_para *, unsigned long, void *, void **);
typedef long (__stdcall *ae_cert_verify_policy_fn)(const char *, void *, ae_cert_policy_para *, ae_cert_policy_status *);
typedef void (__stdcall *ae_cert_free_chain_fn)(void *);

typedef struct ae_schannel_api {
    void *library;
    void *crypt32;
    ae_cert_get_chain_fn get_chain;
    ae_cert_verify_policy_fn verify_policy;
    ae_cert_free_chain_fn free_chain;
    ae_acquire_credentials_fn acquire;
    ae_initialize_context_fn initialize;
    ae_query_context_attributes_fn query;
    ae_encrypt_message_fn encrypt;
    ae_decrypt_message_fn decrypt;
    ae_free_context_buffer_fn free_buffer;
    ae_delete_security_context_fn delete_context;
    ae_free_credentials_handle_fn free_credentials;
} ae_schannel_api;

typedef struct ae_schannel_cred {
    unsigned long dwVersion;
    unsigned long cCreds;
    void *paCred;
    void *hRootStore;
    unsigned long cMappers;
    void *aphMappers;
    unsigned long cSupportedAlgs;
    unsigned long *palgSupportedAlgs;
    unsigned long grbitEnabledProtocols;
    unsigned long dwMinimumCipherStrength;
    unsigned long dwMaximumCipherStrength;
    unsigned long dwSessionLifespan;
    unsigned long dwFlags;
    unsigned long dwCredFormat;
} ae_schannel_cred;

#define AE_SCHANNEL_CRED_VERSION 4UL
#define AE_SCH_USE_STRONG_CRYPTO 0x00400000UL
#define AE_SP_PROT_TLS1_2_CLIENT 0x00000800UL
#define AE_SP_PROT_TLS1_3_CLIENT 0x00002000UL

static ae_schannel_api ae_schannel AE_TLS_UNUSED;
static int ae_schannel_state AE_TLS_UNUSED = 0;

static int ae_schannel_load(void) {
    if (ae_schannel_state != 0) return ae_schannel_state == 1;
    ae_schannel_state = 2;
    ae_schannel.library = LoadLibraryW(L"secur32.dll");
    if (!ae_schannel.library) return 0;
#define AE_SCHANNEL_RESOLVE(field, symbol) do { \
        void *resolved = GetProcAddress(ae_schannel.library, symbol); \
        if (!resolved) return 0; \
        memcpy(&ae_schannel.field, &resolved, sizeof resolved); \
    } while (0)
    AE_SCHANNEL_RESOLVE(acquire, "AcquireCredentialsHandleW");
    AE_SCHANNEL_RESOLVE(initialize, "InitializeSecurityContextW");
    AE_SCHANNEL_RESOLVE(query, "QueryContextAttributesW");
    AE_SCHANNEL_RESOLVE(encrypt, "EncryptMessage");
    AE_SCHANNEL_RESOLVE(decrypt, "DecryptMessage");
    AE_SCHANNEL_RESOLVE(free_buffer, "FreeContextBuffer");
    AE_SCHANNEL_RESOLVE(delete_context, "DeleteSecurityContext");
    AE_SCHANNEL_RESOLVE(free_credentials, "FreeCredentialsHandle");
#undef AE_SCHANNEL_RESOLVE
    ae_schannel.crypt32 = LoadLibraryW(L"crypt32.dll");
    if (!ae_schannel.crypt32) return 0;
#define AE_CRYPT32_RESOLVE(field, symbol) do {         void *resolved = GetProcAddress(ae_schannel.crypt32, symbol);         if (!resolved) return 0;         memcpy(&ae_schannel.field, &resolved, sizeof resolved);     } while (0)
    AE_CRYPT32_RESOLVE(get_chain, "CertGetCertificateChain");
    AE_CRYPT32_RESOLVE(verify_policy, "CertVerifyCertificateChainPolicy");
    AE_CRYPT32_RESOLVE(free_chain, "CertFreeCertificateChain");
#undef AE_CRYPT32_RESOLVE
    ae_schannel_state = 1;
    return 1;
}

// Send every byte of `data` on the socket.
static int ae_tls_win_send_all(int fd, const char *data, unsigned long length) {
    unsigned long sent = 0;
    while (sent < length) {
        const int64_t written = ae_net_tcp_os_send((ae_net_tcp_socket)fd, data + sent, (int64_t)(length - sent));
        if (written <= 0) return 0;
        sent += (unsigned long)written;
    }
    return 1;
}

// Grow the session input buffer and read one chunk into it. Returns the bytes
// read, or 0 at end of stream.
static unsigned long ae_tls_win_fill(ae_tls_slot *slot, int fd) {
    if (slot->in_len == slot->in_cap) {
        const unsigned long grown = slot->in_cap == 0 ? 16384UL : slot->in_cap * 2UL;
        unsigned char *next = (unsigned char *)realloc(slot->in, grown);
        if (!next) ae_trap("out of memory");
        slot->in = next;
        slot->in_cap = grown;
    }
    const int64_t got = ae_net_tcp_os_recv((ae_net_tcp_socket)fd, (char *)slot->in + slot->in_len, (int64_t)(slot->in_cap - slot->in_len));
    if (got <= 0) return 0;
    slot->in_len += (unsigned long)got;
    return (unsigned long)got;
}

#define AE_SECPKG_ATTR_REMOTE_CERT_CONTEXT 0x53UL

static void ae_tls_win_verify_peer(ae_tls_slot *slot, const wchar_t *host, size_t line, size_t column) {
    void *cert = NULL;
    if (ae_schannel.query((ae_sec_handle *)&slot->ctxt, AE_SECPKG_ATTR_REMOTE_CERT_CONTEXT, &cert) != AE_SEC_E_OK || !cert) {
        ae_fail_at("tls_connect: cannot read the server certificate", line, column);
    }
    ae_cert_chain_para chain_para;
    memset(&chain_para, 0, sizeof chain_para);
    chain_para.cb_size = sizeof chain_para;
    void *chain = NULL;
    if (!ae_schannel.get_chain(NULL, cert, NULL, NULL, &chain_para, 0, NULL, &chain) || !chain) {
        ae_fail_at("tls_connect: cannot build the server certificate chain", line, column);
    }
    ae_cert_policy_ssl ssl;
    memset(&ssl, 0, sizeof ssl);
    ssl.cb_size = sizeof ssl;
    ssl.server_name = (wchar_t *)host;
    ae_cert_policy_para policy;
    memset(&policy, 0, sizeof policy);
    policy.cb_size = sizeof policy;
    policy.extra = &ssl;
    ae_cert_policy_status status;
    memset(&status, 0, sizeof status);
    status.cb_size = sizeof status;
    const long ok = ae_schannel.verify_policy((const char *)(intptr_t)4, chain, &policy, &status);
    ae_schannel.free_chain(chain);
    if (!ok || status.error != 0) {
        char message[128];
        snprintf(message, sizeof message, "tls_connect: certificate verification failed (0x%08lx)", (unsigned long)status.error);
        ae_fail_at(message, line, column);
    }
}

static int64_t ae_tls_win_connect(ae_str host, int64_t port, size_t line, size_t column) {
    if (!ae_schannel_load()) ae_fail_at("tls_connect: secur32.dll is not available", line, column);
    const int64_t fd = ae_net_tcp_connect(host, port, line, column);
    int slot_index = -1;
    for (int i = 0; i < AE_TLS_MAX_SLOTS; i++) {
        if (!ae_tls_slots[i].used) { slot_index = i; break; }
    }
    if (slot_index < 0) {
        (void)ae_net_tcp_os_close((ae_net_tcp_socket)(intptr_t)fd);
        ae_fail_at("tls_connect: too many open TLS connections", line, column);
    }
    ae_tls_slot *slot = &ae_tls_slots[slot_index];
    memset(slot, 0, sizeof *slot);
    slot->fd = (int)fd;
    wchar_t target[512];
    const int target_len = MultiByteToWideChar(65001 /* CP_UTF8 */, 0, host.ptr, -1, target, 512);
    if (target_len <= 0) {
        (void)ae_net_tcp_os_close((ae_net_tcp_socket)(intptr_t)fd);
        ae_fail_at("tls_connect: the host name is not valid UTF-8", line, column);
    }
    wchar_t package[] = L"Microsoft Unified Security Protocol Provider";
    // The default credentials of the UNISP package pick the protocol set the
    // machine was provisioned with, which on current Windows excludes TLS 1.3.
    // An explicit SCHANNEL_CRED enables 1.2 and 1.3 with strong crypto, the
    // same set curl's Schannel backend requests.
    ae_schannel_cred cred_data;
    memset(&cred_data, 0, sizeof cred_data);
    cred_data.dwVersion = AE_SCHANNEL_CRED_VERSION;
    cred_data.dwFlags = AE_SCH_USE_STRONG_CRYPTO;
    cred_data.grbitEnabledProtocols = AE_SP_PROT_TLS1_2_CLIENT | AE_SP_PROT_TLS1_3_CLIENT;
    long status = ae_schannel.acquire(NULL, package, AE_SECPKG_CRED_OUTBOUND, NULL, &cred_data, NULL, NULL, (ae_sec_handle *)&slot->cred, NULL);
    if (status != AE_SEC_E_OK) {
        (void)ae_net_tcp_os_close((ae_net_tcp_socket)(intptr_t)fd);
        char message[96];
        snprintf(message, sizeof message, "tls_connect: cannot acquire an SChannel credential (0x%08lx)", (unsigned long)status);
        ae_fail_at(message, line, column);
    }
    slot->have_cred = 1;
    // Handshake input is fed one complete TLS record at a time. SChannel does
    // not retain a record it could not finish parsing, and a read that cut a
    // flight in half is the normal case, so record framing has to live here.
    for (int round = 0; round < 64; round++) {
        unsigned long fed = 0;
        if (slot->have_ctxt && slot->in_len > 0) {
            for (;;) {
                if (slot->in_len >= 5) {
                    fed = 5UL + (((unsigned long)slot->in[3] << 8) | (unsigned long)slot->in[4]);
                    if (slot->in_len >= fed) break;
                }
                if (ae_tls_win_fill(slot, slot->fd) == 0) {
                    ae_fail_at("tls_connect: the server closed during the handshake", line, column);
                }
            }
        }
        ae_sec_buffer output = {0, AE_SECBUFFER_TOKEN, NULL};
        ae_sec_buffer_desc output_desc = {AE_SECBUFFER_VERSION, 1, &output};
        ae_sec_buffer input = {fed, AE_SECBUFFER_TOKEN, fed ? slot->in : NULL};
        ae_sec_buffer_desc input_desc = {AE_SECBUFFER_VERSION, 1, &input};
        unsigned long attributes = 0;
        status = ae_schannel.initialize((ae_sec_handle *)&slot->cred,
                                        slot->have_ctxt ? (ae_sec_handle *)&slot->ctxt : NULL,
                                        target, AE_ISC_FLAGS, 0, 0,
                                        fed ? &input_desc : NULL, 0,
                                        slot->have_ctxt ? NULL : (ae_sec_handle *)&slot->ctxt,
                                        &output_desc, &attributes, NULL);
        slot->have_ctxt = 1;
        if (output.cb_buffer) {
            if (!ae_tls_win_send_all(slot->fd, (const char *)output.pv_buffer, output.cb_buffer)) {
                ae_fail_at("tls_connect: cannot send the handshake token", line, column);
            }
            (void)ae_schannel.free_buffer(output.pv_buffer);
        }
        // The record just handed to SChannel is consumed whether or not it
        // produced a token: a provider that returns EXTRA points into the
        // same buffer, and the tail then moves to the front.
        unsigned long extra = 0;
        if (input.buffer_type == AE_SECBUFFER_EXTRA) extra = input.cb_buffer;
        const unsigned long consumed = fed > extra ? fed - extra : 0;
        if (status == AE_SEC_E_INCOMPLETE_MESSAGE) {
            if (ae_tls_win_fill(slot, slot->fd) == 0) {
                ae_fail_at("tls_connect: the server closed during the handshake", line, column);
            }
            continue;
        }
        if (status != AE_SEC_I_CONTINUE_NEEDED && status != AE_SEC_I_INCOMPLETE_CREDENTIALS && status != AE_SEC_E_OK) {
            char message[96];
            snprintf(message, sizeof message, "tls_connect: handshake failed (0x%08lx)", (unsigned long)status);
            ae_fail_at(message, line, column);
        }
        const unsigned long remaining = slot->in_len > consumed ? slot->in_len - consumed : 0;
        if (remaining) memmove(slot->in, slot->in + consumed, remaining);
        slot->in_len = remaining;
        if (status == AE_SEC_E_OK) break;
        if (fed == 0 || output.cb_buffer > 0) {
            if (ae_tls_win_fill(slot, slot->fd) == 0) {
                ae_fail_at("tls_connect: the server closed during the handshake", line, column);
            }
        }
    }
    if (status != AE_SEC_E_OK) ae_fail_at("tls_connect: the handshake did not complete", line, column);
    ae_tls_win_verify_peer(slot, target, line, column);
    ae_sec_stream_sizes sizes;
    memset(&sizes, 0, sizeof sizes);
    if (ae_schannel.query((ae_sec_handle *)&slot->ctxt, AE_SECPKG_ATTR_STREAM_SIZES, &sizes) != AE_SEC_E_OK) {
        ae_fail_at("tls_connect: cannot query the stream sizes", line, column);
    }
    slot->header_size = sizes.header;
    slot->trailer_size = sizes.trailer;
    slot->max_message = sizes.maximum_message;
    slot->used = 1;
    return (int64_t)(slot_index + 1);
}

static int64_t ae_tls_win_send(int64_t handle, ae_str data, size_t line, size_t column) {
    const int index = ae_tls_slot_of(handle);
    if (index < 0) ae_fail_at("tls_send on a closed handle", line, column);
    ae_tls_slot *slot = &ae_tls_slots[index];
    if (data.len <= 0) return 0;
    if (slot->max_message == 0) ae_fail_at("tls_send: the TLS record limit is zero", line, column);
    unsigned long offset = 0;
    const unsigned long length = (unsigned long)data.len;
    while (offset < length) {
        const unsigned long chunk = length - offset < slot->max_message
            ? length - offset : slot->max_message;
        const unsigned long total = slot->header_size + chunk + slot->trailer_size;
        unsigned char *buffer = (unsigned char *)malloc(total);
        if (!buffer) ae_trap("out of memory");
        memcpy(buffer + slot->header_size, data.ptr + offset, chunk);
        ae_sec_buffer buffers[4];
        buffers[0].cb_buffer = slot->header_size;
        buffers[0].buffer_type = AE_SECBUFFER_STREAM_HEADER;
        buffers[0].pv_buffer = buffer;
        buffers[1].cb_buffer = chunk;
        buffers[1].buffer_type = AE_SECBUFFER_DATA;
        buffers[1].pv_buffer = buffer + slot->header_size;
        buffers[2].cb_buffer = slot->trailer_size;
        buffers[2].buffer_type = AE_SECBUFFER_STREAM_TRAILER;
        buffers[2].pv_buffer = buffer + slot->header_size + chunk;
        buffers[3].cb_buffer = 0;
        buffers[3].buffer_type = AE_SECBUFFER_EMPTY;
        buffers[3].pv_buffer = NULL;
        ae_sec_buffer_desc desc = {AE_SECBUFFER_VERSION, 4, buffers};
        const long status = ae_schannel.encrypt((ae_sec_handle *)&slot->ctxt, 0, &desc, 0);
        if (status != AE_SEC_E_OK) {
            free(buffer);
            char message[96];
            snprintf(message, sizeof message, "tls_send: encryption failed (0x%08lx)", (unsigned long)status);
            ae_fail_at(message, line, column);
        }
        const int ok = ae_tls_win_send_all(slot->fd, (const char *)buffer, total);
        free(buffer);
        if (!ok) ae_fail_at("tls_send: the connection closed", line, column);
        offset += chunk;
    }
    return data.len;
}

static ae_str ae_tls_win_recv(int64_t handle, int64_t limit, size_t line, size_t column) {
    const int index = ae_tls_slot_of(handle);
    if (index < 0) ae_fail_at("tls_recv on a closed handle", line, column);
    ae_tls_slot *slot = &ae_tls_slots[index];
    if (limit < 0) limit = 0;
    // Bytes held over from a record that was larger than the caller's limit.
    if (slot->pending_len > slot->pending_pos) {
        const unsigned long available = slot->pending_len - slot->pending_pos;
        const unsigned long take = available < (unsigned long)limit ? available : (unsigned long)limit;
        char *held = (char *)ae_alloc_try((size_t)take + 1u);
        if (!held) ae_trap("out of memory");
        memcpy(held, slot->pending + slot->pending_pos, take);
        held[take] = 0;
        slot->pending_pos += take;
        if (slot->pending_pos == slot->pending_len) {
            slot->pending_len = 0;
            slot->pending_pos = 0;
        }
        return ae_str_from_parts(held, (int64_t)take, true);
    }
    for (;;) {
        // A whole TLS record: five-byte header, then the declared length.
        unsigned long record = 0;
        for (;;) {
            if (slot->in_len >= 5) {
                record = 5UL + (((unsigned long)slot->in[3] << 8) | (unsigned long)slot->in[4]);
                if (slot->in_len >= record) break;
            }
            if (ae_tls_win_fill(slot, slot->fd) == 0) return ae_str_from_parts("", 0, false);
        }
        ae_sec_buffer buffers[4];
        buffers[0].cb_buffer = record;
        buffers[0].buffer_type = AE_SECBUFFER_DATA;
        buffers[0].pv_buffer = slot->in;
        for (int i = 1; i < 4; i++) {
            buffers[i].cb_buffer = 0;
            buffers[i].buffer_type = AE_SECBUFFER_EMPTY;
            buffers[i].pv_buffer = NULL;
        }
        ae_sec_buffer_desc desc = {AE_SECBUFFER_VERSION, 4, buffers};
        unsigned long quality = 0;
        const long status = ae_schannel.decrypt((ae_sec_handle *)&slot->ctxt, &desc, 0, &quality);
        if (status == AE_SEC_E_INCOMPLETE_MESSAGE) {
            if (ae_tls_win_fill(slot, slot->fd) == 0) return ae_str_from_parts("", 0, false);
            continue;
        }
        if (status == AE_SEC_I_CONTEXT_EXPIRED) {
            slot->in_len = 0;
            return ae_str_from_parts("", 0, false);
        }
        if (status != AE_SEC_E_OK) {
            char message[96];
            snprintf(message, sizeof message, "tls_recv: decryption failed (0x%08lx)", (unsigned long)status);
            ae_fail_at(message, line, column);
        }
        // SChannel reports the decrypted record as a stream header buffer
        // followed by the data buffer, so the plaintext is whichever buffer
        // carries SECBUFFER_DATA, not buffers[0]. Any following record is
        // reported as SECBUFFER_EXTRA and stays in the transport buffer.
        ae_sec_buffer *plain_buffer = NULL;
        unsigned long extra = 0;
        for (int i = 0; i < 4; i++) {
            if (buffers[i].buffer_type == AE_SECBUFFER_DATA) plain_buffer = &buffers[i];
            if (buffers[i].buffer_type == AE_SECBUFFER_EXTRA) extra = buffers[i].cb_buffer;
        }
        (void)extra;
        const unsigned long plain = plain_buffer ? plain_buffer->cb_buffer : 0;
        const char *plain_text = plain_buffer ? (const char *)plain_buffer->pv_buffer : "";
        if (plain == 0) {
            // A record that carries no application data (a TLS 1.3 session
            // ticket, a key update or an alert) leaves nothing to return.
            const unsigned long remaining = slot->in_len > record ? slot->in_len - record : 0;
            if (remaining) memmove(slot->in, slot->in + record, remaining);
            slot->in_len = remaining;
            continue;
        }
        if (plain > (unsigned long)limit) {
            // Hand back what fits; keep the remainder for the next call. The
            // plaintext lives inside the transport buffer, so every copy out
            // must happen before the consumed record is moved to the front.
            unsigned long keep = plain - (unsigned long)limit;
            if (slot->pending_cap < keep) {
                unsigned char *grown = (unsigned char *)realloc(slot->pending, keep);
                if (!grown) ae_trap("out of memory");
                slot->pending = grown;
                slot->pending_cap = keep;
            }
            memcpy(slot->pending, plain_text + limit, keep);
            slot->pending_len = keep;
            slot->pending_pos = 0;
            const unsigned long take = (unsigned long)limit;
            char *out = (char *)ae_alloc_try((size_t)take + 1u);
            if (!out) ae_trap("out of memory");
            memcpy(out, plain_text, take);
            out[take] = 0;
            const unsigned long remaining = slot->in_len > record ? slot->in_len - record : 0;
            if (remaining) memmove(slot->in, slot->in + record, remaining);
            slot->in_len = remaining;
            return ae_str_from_parts(out, (int64_t)take, true);
        }
        char *out = (char *)ae_alloc_try((size_t)plain + 1u);
        if (!out) ae_trap("out of memory");
        memcpy(out, plain_text, plain);
        out[plain] = 0;
        const unsigned long remaining = slot->in_len > record ? slot->in_len - record : 0;
        if (remaining) memmove(slot->in, slot->in + record, remaining);
        slot->in_len = remaining;
        return ae_str_from_parts(out, (int64_t)plain, true);
    }
}

static int64_t ae_tls_win_close(int64_t handle) {
    const int index = ae_tls_slot_of(handle);
    if (index < 0) return 0;
    ae_tls_slot *slot = &ae_tls_slots[index];
    if (slot->have_ctxt) (void)ae_schannel.delete_context((ae_sec_handle *)&slot->ctxt);
    if (slot->have_cred) (void)ae_schannel.free_credentials((ae_sec_handle *)&slot->cred);
    (void)ae_net_tcp_os_close((ae_net_tcp_socket)slot->fd);
    free(slot->in);
    free(slot->pending);
    memset(slot, 0, sizeof *slot);
    return 0;
}
#endif

static inline int64_t ae_tls_connect(ae_str host, int64_t port, size_t line, size_t column) {
#ifndef _WIN32
    if (!ae_tls_load()) ae_fail_at("tls_connect: libssl.so.3 is not available", line, column);
    const int64_t fd = ae_net_tcp_connect(host, port, line, column);
    void *ctx = ae_tls.ssl_ctx_new(ae_tls.tls_client_method());
    if (!ctx) {
        (void)ae_net_tcp_os_close((ae_net_tcp_socket)(intptr_t)fd);
        ae_fail_at("tls_connect: cannot create a TLS context", line, column);
    }
    (void)ae_tls.ssl_ctx_set_default_verify_paths(ctx);
    ae_tls.ssl_ctx_set_verify(ctx, 1, NULL);
    void *ssl = ae_tls.ssl_new(ctx);
    if (!ssl) {
        ae_tls.ssl_ctx_free(ctx);
        (void)ae_net_tcp_os_close((ae_net_tcp_socket)(intptr_t)fd);
        ae_fail_at("tls_connect: cannot create a TLS session", line, column);
    }
    if (ae_tls.ssl_set_fd(ssl, (int)fd) != 1) {
        ae_tls.ssl_free(ssl);
        ae_tls.ssl_ctx_free(ctx);
        (void)ae_net_tcp_os_close((ae_net_tcp_socket)(intptr_t)fd);
        ae_fail_at("tls_connect: cannot bind the socket", line, column);
    }
    char *host_name = (char *)malloc((size_t)host.len + 1u);
    if (!host_name) {
        ae_tls.ssl_free(ssl);
        ae_tls.ssl_ctx_free(ctx);
        (void)ae_net_tcp_os_close((ae_net_tcp_socket)(intptr_t)fd);
        ae_fail_at("tls_connect: out of memory", line, column);
    }
    memcpy(host_name, host.ptr, (size_t)host.len);
    host_name[host.len] = 0;
    int is_ip = 0;
    for (int64_t i = 0; i < host.len; i++) {
        const char ch = host_name[i];
        if (ch == ':') { is_ip = 1; break; }
        if (ch != '.' && (ch < '0' || ch > '9')) { is_ip = 0; break; }
        if (i + 1 == host.len && ch >= '0' && ch <= '9') is_ip = 1;
    }
    int host_ok = 0;
    if (is_ip) {
        void *param = ae_tls.ssl_get0_param(ssl);
        host_ok = param && ae_tls.x509_verify_param_set1_ip_asc(param, host_name) == 1;
    } else {
        host_ok = ae_tls.ssl_set1_host(ssl, host_name) == 1;
    }
    // SNI expects the name independently of the certificate constraint above.
    if (!is_ip) (void)ae_tls.ssl_ctrl(ssl, 55, 0, (void *)host_name);
    if (!host_ok) {
        free(host_name);
        ae_tls.ssl_free(ssl);
        ae_tls.ssl_ctx_free(ctx);
        (void)ae_net_tcp_os_close((ae_net_tcp_socket)(intptr_t)fd);
        ae_fail_at("tls_connect: cannot configure certificate host verification", line, column);
    }
    if (ae_tls.ssl_connect(ssl) != 1) {
        char message[320];
        char detail[240];
        ae_tls_last_error(detail, sizeof detail);
        snprintf(message, sizeof message, "tls_connect: handshake failed: %s", detail);
        free(host_name);
        ae_tls.ssl_free(ssl);
        ae_tls.ssl_ctx_free(ctx);
        (void)ae_net_tcp_os_close((ae_net_tcp_socket)(intptr_t)fd);
        ae_fail_at(message, line, column);
    }
    const long verify_result = ae_tls.ssl_get_verify_result(ssl);
    if (verify_result != 0) {
        char message[160];
        snprintf(message, sizeof message, "tls_connect: certificate verification failed (%ld)", verify_result);
        free(host_name);
        ae_tls.ssl_free(ssl);
        ae_tls.ssl_ctx_free(ctx);
        (void)ae_net_tcp_os_close((ae_net_tcp_socket)(intptr_t)fd);
        ae_fail_at(message, line, column);
    }
    free(host_name);
    int slot = -1;
    for (int i = 0; i < AE_TLS_MAX_SLOTS; i++) {
        if (!ae_tls_slots[i].used) { slot = i; break; }
    }
    if (slot < 0) {
        ae_tls.ssl_free(ssl);
        ae_tls.ssl_ctx_free(ctx);
        (void)ae_net_tcp_os_close((ae_net_tcp_socket)(intptr_t)fd);
        ae_fail_at("tls_connect: too many open TLS connections", line, column);
    }
    ae_tls_slots[slot].ssl = ssl;
    ae_tls_slots[slot].ctx = ctx;
    ae_tls_slots[slot].fd = (int)fd;
    ae_tls_slots[slot].used = 1;
    return (int64_t)(slot + 1);
#else
    return ae_tls_win_connect(host, port, line, column);
#endif
}

static inline int64_t ae_tls_send(int64_t handle, ae_str data, size_t line, size_t column) {
#ifdef _WIN32
    return ae_tls_win_send(handle, data, line, column);
#else
    const int slot = ae_tls_slot_of(handle);
    if (slot < 0) ae_fail_at("tls_send on a closed handle", line, column);
    void *ssl = ae_tls_slots[slot].ssl;
    int64_t total = 0;
    while (total < data.len) {
        const int written = ae_tls.ssl_write(ssl, data.ptr + total, (int)(data.len - total));
        if (written > 0) { total += written; continue; }
        const int err = ae_tls.ssl_get_error(ssl, written);
        if (err == 2 || err == 3) continue;
        char message[320];
        char detail[240];
        ae_tls_last_error(detail, sizeof detail);
        snprintf(message, sizeof message, "tls_send failed: %s", detail);
        ae_fail_at(message, line, column);
    }
    return total;
#endif
}

static inline ae_str ae_tls_recv(int64_t handle, int64_t limit, size_t line, size_t column) {
#ifdef _WIN32
    return ae_tls_win_recv(handle, limit, line, column);
#else
    const int slot = ae_tls_slot_of(handle);
    if (slot < 0) ae_fail_at("tls_recv on a closed handle", line, column);
    if (limit < 0) limit = 0;
    char *buffer = (char *)ae_alloc_try((size_t)limit + 1u);
    if (!buffer) ae_trap("out of memory");
    void *ssl = ae_tls_slots[slot].ssl;
    for (;;) {
        const int got = ae_tls.ssl_read(ssl, buffer, (int)limit);
        if (got > 0) {
            buffer[got] = 0;
            return ae_str_from_parts(buffer, got, true);
        }
        const int err = ae_tls.ssl_get_error(ssl, got);
        if (err == 6) {
            free(buffer);
            return ae_str_from_parts("", 0, false);
        }
        if (err == 2 || err == 3) continue;
        char message[320];
        char detail[240];
        ae_tls_last_error(detail, sizeof detail);
        snprintf(message, sizeof message, "tls_recv failed: %s", detail);
        free(buffer);
        ae_fail_at(message, line, column);
    }
#endif
}

static int64_t ae_tls_wait_read_ffi(int64_t handle, int64_t timeout_ms) {
#ifndef _WIN32
    const int index = ae_tls_slot_of(handle);
    if (index < 0 || timeout_ms < 0 || timeout_ms > 3600000) return -1;
    ae_tls_slot *slot = &ae_tls_slots[index];
    if (slot->fd < 0) return -1;
    if (ae_tls_state == 1 && ae_tls.ssl_pending && ae_tls.ssl_pending(slot->ssl) > 0) return 1;
    const int ready = ae_net_tcp_os_wait_read(
        (ae_net_tcp_socket)(intptr_t)slot->fd, timeout_ms, 0, 0);
    return ready < 0 ? -1 : (ready > 0 ? 1 : 0);
#else
    const int index = ae_tls_slot_of(handle);
    if (index < 0 || timeout_ms < 0 || timeout_ms > 3600000) return -1;
    ae_tls_slot *slot = &ae_tls_slots[index];
    if (slot->pending_len > slot->pending_pos) return 1;
    if (slot->fd < 0) return -1;
    const int ready = ae_net_tcp_os_wait_read(
        (ae_net_tcp_socket)(intptr_t)slot->fd, timeout_ms, 0, 0);
    return ready < 0 ? -1 : (ready > 0 ? 1 : 0);
#endif
}

static inline int64_t ae_tls_close(int64_t handle, size_t line, size_t column) {
#ifdef _WIN32
    (void)line;
    (void)column;
    return ae_tls_win_close(handle);
#else
    (void)line;
    (void)column;
    const int slot = ae_tls_slot_of(handle);
    if (slot < 0) return 0;
    (void)ae_tls.ssl_shutdown(ae_tls_slots[slot].ssl);
    ae_tls.ssl_free(ae_tls_slots[slot].ssl);
    ae_tls.ssl_ctx_free(ae_tls_slots[slot].ctx);
    (void)ae_net_tcp_os_close((ae_net_tcp_socket)ae_tls_slots[slot].fd);
    ae_tls_slots[slot].ssl = NULL;
    ae_tls_slots[slot].ctx = NULL;
    ae_tls_slots[slot].fd = -1;
    ae_tls_slots[slot].used = 0;
    return 0;
#endif
}

// Native plugin host. A plugin exports `const char *entry(const char *input)`.
// The host copies both directions, so plugin-owned static memory never enters
// the AE allocator and a plugin may reuse one result buffer per call.
//
// POSIX isolates every loaded library behind a small worker process. A plugin
// that crashes or hangs therefore terminates only its worker; the host reports
// the failure at the call site before it exits. Windows keeps the in-process
// loader until its process creation and handle-transfer path has native
// verification.
#ifndef _WIN32
#include <sys/wait.h>
#include <signal.h>
#include <poll.h>
#else
extern __declspec(dllimport) void * __stdcall LoadLibraryW(const wchar_t *name);
extern __declspec(dllimport) void * __stdcall GetProcAddress(void *module, const char *name);
extern __declspec(dllimport) int __stdcall FreeLibrary(void *module);
#endif
#define AE_PLUGIN_MAX_SLOTS 32
#define AE_PLUGIN_RESULT_LIMIT (16u * 1024u * 1024u)
#define AE_PLUGIN_DEFAULT_TIMEOUT_MS 30000
#if defined(__GNUC__) || defined(__clang__)
#define AE_PLUGIN_UNUSED __attribute__((unused))
#else
#define AE_PLUGIN_UNUSED
#endif
typedef struct {
    void *library;
    int used;
#ifndef _WIN32
    int cmd_fd;
    int resp_fd;
    int64_t pid;
    char *manifest;
    size_t manifest_len;
#endif
} ae_plugin_slot;
static ae_plugin_slot ae_plugin_slots[AE_PLUGIN_MAX_SLOTS] AE_PLUGIN_UNUSED;
static atomic_flag ae_plugin_table_lock AE_PLUGIN_UNUSED = ATOMIC_FLAG_INIT;

static inline void ae_plugin_table_acquire(void) {
    while (atomic_flag_test_and_set_explicit(&ae_plugin_table_lock, memory_order_acquire)) {
    }
}

static inline void ae_plugin_table_release(void) {
    atomic_flag_clear_explicit(&ae_plugin_table_lock, memory_order_release);
}

static inline size_t ae_plugin_text_length(const char *text) {
    const size_t limit = AE_PLUGIN_RESULT_LIMIT;
    size_t length = 0;
    while (length <= limit && text[length]) length++;
    return length;
}

static inline int ae_plugin_slot_of(int64_t handle) {
    if (handle < 1 || handle > AE_PLUGIN_MAX_SLOTS) return -1;
    if (!ae_plugin_slots[handle - 1].used) return -1;
    return (int)(handle - 1);
}

static inline char *ae_plugin_cstr(ae_str text) {
    char *out = (char *)ae_alloc_try((size_t)text.len + 1u);
    if (!out) ae_trap("out of memory");
    if (text.len > 0) memcpy(out, text.ptr, (size_t)text.len);
    out[text.len] = 0;
    return out;
}

#ifndef _WIN32
static int ae_plugin_timeout_ms(void) {
    const char *raw = getenv("AE_PLUGIN_TIMEOUT_MS");
    if (!raw || !*raw) return AE_PLUGIN_DEFAULT_TIMEOUT_MS;
    char *end = NULL;
    errno = 0;
    const long value = strtol(raw, &end, 10);
    if (errno != 0 || end == raw || *end || value < 1 || value > 3600000) {
        return AE_PLUGIN_DEFAULT_TIMEOUT_MS;
    }
    return (int)value;
}

static int ae_plugin_wait_fd(int fd, short events, int64_t deadline) {
    for (;;) {
        int wait_ms = -1;
        if (deadline > 0) {
            const int64_t remaining = deadline - ae_mono_ms();
            if (remaining <= 0) return 0;
            wait_ms = remaining > INT_MAX ? INT_MAX : (int)remaining;
        }
        struct pollfd item;
        item.fd = fd;
        item.events = events;
        item.revents = 0;
        const int ready = poll(&item, 1, wait_ms);
        if (ready < 0) {
            if (errno == EINTR) continue;
            return -1;
        }
        if (ready == 0) return 0;
        if (item.revents & events) return 1;
        if (item.revents & (POLLERR | POLLHUP | POLLNVAL)) return -1;
    }
}

static int ae_plugin_write_fd(int fd, const void *data, size_t length, int64_t deadline) {
    const char *cursor = (const char *)data;
    while (length > 0) {
        if (ae_plugin_wait_fd(fd, POLLOUT, deadline) != 1) return -1;
        const ssize_t wrote = write(fd, cursor, length);
        if (wrote < 0) {
            if (errno == EINTR) continue;
            return -1;
        }
        cursor += (size_t)wrote;
        length -= (size_t)wrote;
    }
    return 0;
}

static int ae_plugin_read_fd(int fd, void *data, size_t length, int64_t deadline) {
    char *cursor = (char *)data;
    while (length > 0) {
        if (ae_plugin_wait_fd(fd, POLLIN, deadline) != 1) return -1;
        const ssize_t got = read(fd, cursor, length);
        if (got < 0) {
            if (errno == EINTR) continue;
            return -1;
        }
        if (got == 0) return 0;
        cursor += (size_t)got;
        length -= (size_t)got;
    }
    return 1;
}

static int ae_plugin_worker_send(int fd, uint32_t status, const char *text) {
    const size_t length = text ? strlen(text) : 0;
    if (length > AE_PLUGIN_RESULT_LIMIT) return -1;
    uint32_t header[2];
    header[0] = status;
    header[1] = (uint32_t)length;
    if (ae_plugin_write_fd(fd, header, sizeof header, 0) != 0) return -1;
    if (length > 0 && ae_plugin_write_fd(fd, text, length, 0) != 0) return -1;
    return 0;
}

static int ae_plugin_worker_main(const char *cmd_arg, const char *resp_arg, const char *path) {
    char *end = NULL;
    errno = 0;
    const long cmd_fd = strtol(cmd_arg, &end, 10);
    if (errno != 0 || end == cmd_arg || *end || cmd_fd < 0 || cmd_fd > INT_MAX) return 2;
    errno = 0;
    const long resp_fd = strtol(resp_arg, &end, 10);
    if (errno != 0 || end == resp_arg || *end || resp_fd < 0 || resp_fd > INT_MAX) return 2;
    if (!freopen("/dev/null", "w", stdout)) return 2;
    if (!freopen("/dev/null", "w", stderr)) return 2;
    void *library = dlopen(path, RTLD_NOW | RTLD_LOCAL);
    if (!library) {
        (void)ae_plugin_worker_send((int)resp_fd, 1, "plugin_open: cannot load the shared library");
        return 1;
    }
    int plugin_abi = 1;
    void *abi_raw = dlsym(library, "ae_plugin_abi_version");
    if (abi_raw) {
        int (*abi_version)(void) = NULL;
        memcpy(&abi_version, &abi_raw, sizeof abi_version);
        plugin_abi = abi_version ? abi_version() : 0;
        if (plugin_abi < 1 || plugin_abi > 2) {
            (void)ae_plugin_worker_send((int)resp_fd, 1, "plugin_open: unsupported plugin ABI");
            (void)dlclose(library);
            return 1;
        }
    }
    void *init_raw = dlsym(library, "ae_plugin_init");
    if (init_raw) {
        int (*initialize)(const char *) = NULL;
        memcpy(&initialize, &init_raw, sizeof initialize);
        if (initialize && initialize("") != 0) {
            (void)ae_plugin_worker_send((int)resp_fd, 1, "plugin_open: plugin initialization failed");
            (void)dlclose(library);
            return 1;
        }
    }
    const char *manifest_text = NULL;
    void *manifest_raw = dlsym(library, "ae_plugin_manifest");
    if (manifest_raw) {
        const char *(*manifest_fn)(void) = NULL;
        memcpy(&manifest_fn, &manifest_raw, sizeof manifest_fn);
        if (manifest_fn) manifest_text = manifest_fn();
    }
    char default_manifest[32];
    if (!manifest_text) {
        snprintf(default_manifest, sizeof default_manifest, "{\"abi\":%d}", plugin_abi);
        manifest_text = default_manifest;
    }
    if (ae_plugin_worker_send((int)resp_fd, 0, manifest_text) != 0) {
        (void)dlclose(library);
        return 1;
    }
    void *v2_raw = dlsym(library, "ae_plugin_call_v2");
    for (;;) {
        uint32_t header[2];
        const int got = ae_plugin_read_fd((int)cmd_fd, header, sizeof header, 0);
        if (got == 0) break;
        if (got < 0) break;
        const size_t symbol_len = header[0];
        const size_t input_len = header[1];
        if (symbol_len > AE_PLUGIN_RESULT_LIMIT || input_len > AE_PLUGIN_RESULT_LIMIT) {
            (void)ae_plugin_worker_send((int)resp_fd, 2, "plugin_call: request exceeds 16 MiB");
            continue;
        }
        char *symbol = (char *)malloc(symbol_len + 1);
        char *input = (char *)malloc(input_len + 1);
        if (!symbol || !input) {
            free(symbol);
            free(input);
            (void)ae_plugin_worker_send((int)resp_fd, 2, "plugin_call: out of memory");
            continue;
        }
        if (symbol_len > 0 && ae_plugin_read_fd((int)cmd_fd, symbol, symbol_len, 0) != 1) {
            free(symbol);
            free(input);
            break;
        }
        if (input_len > 0 && ae_plugin_read_fd((int)cmd_fd, input, input_len, 0) != 1) {
            free(symbol);
            free(input);
            break;
        }
        symbol[symbol_len] = 0;
        input[input_len] = 0;
        const char *result = "";
        if (v2_raw) {
            typedef int (*ae_plugin_v2_entry)(const char *, const char *, const char **);
            ae_plugin_v2_entry entry2 = NULL;
            memcpy(&entry2, &v2_raw, sizeof entry2);
            const char *output = NULL;
            const int plugin_status = entry2(symbol, input, &output);
            if (plugin_status != 0) {
                const char *message = output ? output : "plugin_call: plugin reported an error";
                (void)ae_plugin_worker_send((int)resp_fd, 2, message);
                free(symbol);
                free(input);
                continue;
            }
            result = output ? output : "";
        } else {
            void *raw = dlsym(library, symbol);
            if (!raw) {
                free(symbol);
                free(input);
                (void)ae_plugin_worker_send((int)resp_fd, 2, "plugin_call: the export is missing");
                continue;
            }
            typedef const char *(*ae_plugin_entry)(const char *);
            ae_plugin_entry entry = NULL;
            memcpy(&entry, &raw, sizeof entry);
            result = entry(input);
            if (!result) result = "";
        }
        const size_t result_len = ae_plugin_text_length(result);
        if (result_len > AE_PLUGIN_RESULT_LIMIT) {
            free(symbol);
            free(input);
            (void)ae_plugin_worker_send((int)resp_fd, 2, "plugin_call: result exceeds 16 MiB");
            continue;
        }
        uint32_t result_header[2];
        result_header[0] = 0;
        result_header[1] = (uint32_t)result_len;
        int failed = ae_plugin_write_fd((int)resp_fd, result_header, sizeof result_header, 0) != 0;
        if (!failed && result_len > 0) {
            failed = ae_plugin_write_fd((int)resp_fd, result, result_len, 0) != 0;
        }
        free(symbol);
        free(input);
        if (failed) break;
    }
    void *shutdown_raw = dlsym(library, "ae_plugin_shutdown");
    if (shutdown_raw) {
        void (*shutdown)(void) = NULL;
        memcpy(&shutdown, &shutdown_raw, sizeof shutdown);
        if (shutdown) shutdown();
    }
    (void)dlclose(library);
    return 0;
}

static int ae_plugin_worker_hook(int argc, char **argv) {
    if (argc != 5 || strcmp(argv[1], "--ae-plugin-worker") != 0) return -1;
    return ae_plugin_worker_main(argv[2], argv[3], argv[4]);
}

static int ae_plugin_executable_path(char *buffer, size_t capacity) {
    if (capacity == 0) return -1;
    const ssize_t length = readlink("/proc/self/exe", buffer, capacity - 1);
    if (length >= 0) {
        buffer[(size_t)length] = 0;
        return 0;
    }
    if (ae_argv_g && ae_argc_g > 0 && ae_argv_g[0] && ae_argv_g[0][0]) {
        const size_t source = strlen(ae_argv_g[0]);
        if (source >= capacity) return -1;
        memcpy(buffer, ae_argv_g[0], source + 1);
        return 0;
    }
    return -1;
}

static int ae_plugin_read_reply(int fd, uint32_t *status, char **text, size_t *length, int64_t deadline) {
    uint32_t header[2];
    if (ae_plugin_read_fd(fd, header, sizeof header, deadline) != 1) return -1;
    if (header[1] > AE_PLUGIN_RESULT_LIMIT) return -1;
    char *payload = NULL;
    if (header[1] > 0) {
        payload = (char *)malloc((size_t)header[1] + 1u);
        if (!payload) return -1;
        if (ae_plugin_read_fd(fd, payload, header[1], deadline) != 1) {
            free(payload);
            return -1;
        }
        payload[header[1]] = 0;
    }
    *status = header[0];
    *text = payload;
    *length = header[1];
    return 0;
}

static void ae_plugin_stop_slot_locked(int index, int force) {
    ae_plugin_slot *slot = &ae_plugin_slots[index];
    if (!slot->used) return;
    slot->used = 0;
    free(slot->manifest);
    slot->manifest = NULL;
    slot->manifest_len = 0;
    if (slot->cmd_fd >= 0) {
        (void)close(slot->cmd_fd);
        slot->cmd_fd = -1;
    }
    if (slot->resp_fd >= 0) {
        (void)close(slot->resp_fd);
        slot->resp_fd = -1;
    }
    if (slot->pid > 0) {
        if (force) {
            (void)kill((pid_t)slot->pid, SIGKILL);
            int status = 0;
            (void)waitpid((pid_t)slot->pid, &status, 0);
            slot->pid = 0;
            return;
        }
        const int64_t deadline = ae_mono_ms() + 1000;
        int status = 0;
        while (ae_mono_ms() < deadline) {
            const pid_t waited = waitpid((pid_t)slot->pid, &status, WNOHANG);
            if (waited == (pid_t)slot->pid || (waited < 0 && errno != EINTR)) break;
            (void)poll(NULL, 0, 10);
        }
        if (waitpid((pid_t)slot->pid, &status, WNOHANG) == 0) {
            (void)kill((pid_t)slot->pid, SIGKILL);
            (void)waitpid((pid_t)slot->pid, &status, 0);
        }
        slot->pid = 0;
    }
}

static void ae_plugin_cleanup(void) {
    ae_plugin_table_acquire();
    for (int i = 0; i < AE_PLUGIN_MAX_SLOTS; i++) {
        if (ae_plugin_slots[i].used) ae_plugin_stop_slot_locked(i, 1);
    }
    ae_plugin_table_release();
}

static atomic_flag ae_plugin_cleanup_registered AE_PLUGIN_UNUSED = ATOMIC_FLAG_INIT;

static void ae_plugin_register_cleanup(void) {
    if (!atomic_flag_test_and_set_explicit(&ae_plugin_cleanup_registered, memory_order_acquire)) {
        (void)atexit(ae_plugin_cleanup);
    }
}
#else
static int ae_plugin_worker_hook(int argc, char **argv) {
    (void)argc;
    (void)argv;
    return -1;
}
#endif

static inline int64_t ae_plugin_open(ae_str path, size_t line, size_t column) {
    ae_plugin_table_acquire();
    int index = -1;
    for (int i = 0; i < AE_PLUGIN_MAX_SLOTS; i++) {
        if (!ae_plugin_slots[i].used) { index = i; break; }
    }
    if (index < 0) {
        ae_plugin_table_release();
        ae_fail_at("plugin_open: too many loaded plugins", line, column);
    }
#ifdef _WIN32
    void *library = NULL;
    wchar_t *wide = ae_path_wide(path);
    if (wide) {
        library = LoadLibraryW(wide);
        free(wide);
    }
    if (!library) {
        ae_plugin_table_release();
        ae_fail_at("plugin_open: cannot load the shared library", line, column);
    }
    ae_plugin_slots[index].library = library;
    ae_plugin_slots[index].used = 1;
    ae_plugin_table_release();
    return (int64_t)(index + 1);
#else
    char executable[4096];
    if (ae_plugin_executable_path(executable, sizeof executable) != 0) {
        ae_plugin_table_release();
        ae_fail_at("plugin_open: cannot determine the host executable", line, column);
    }
    char *name = ae_plugin_cstr(path);
    int command_pipe[2] = { -1, -1 };
    int response_pipe[2] = { -1, -1 };
    if (pipe(command_pipe) != 0 || pipe(response_pipe) != 0) {
        free(name);
        if (command_pipe[0] >= 0) { close(command_pipe[0]); close(command_pipe[1]); }
        if (response_pipe[0] >= 0) { close(response_pipe[0]); close(response_pipe[1]); }
        ae_plugin_table_release();
        ae_fail_at("plugin_open: cannot create worker pipes", line, column);
    }
    (void)fcntl(command_pipe[0], F_SETFD, FD_CLOEXEC);
    (void)fcntl(command_pipe[1], F_SETFD, FD_CLOEXEC);
    (void)fcntl(response_pipe[0], F_SETFD, FD_CLOEXEC);
    (void)fcntl(response_pipe[1], F_SETFD, FD_CLOEXEC);
    const pid_t child = fork();
    if (child < 0) {
        free(name);
        close(command_pipe[0]);
        close(command_pipe[1]);
        close(response_pipe[0]);
        close(response_pipe[1]);
        ae_plugin_table_release();
        ae_fail_at("plugin_open: cannot start the plugin worker", line, column);
    }
    if (child == 0) {
        close(command_pipe[1]);
        close(response_pipe[0]);
        char command_arg[32];
        char response_arg[32];
        snprintf(command_arg, sizeof command_arg, "%d", command_pipe[0]);
        snprintf(response_arg, sizeof response_arg, "%d", response_pipe[1]);
        (void)fcntl(command_pipe[0], F_SETFD, 0);
        (void)fcntl(response_pipe[1], F_SETFD, 0);
        char *arguments[] = {
            executable,
            (char *)"--ae-plugin-worker",
            command_arg,
            response_arg,
            name,
            NULL,
        };
        if (strchr(executable, '/')) execv(executable, arguments);
        else execvp(executable, arguments);
        _exit(127);
    }
    close(command_pipe[0]);
    close(response_pipe[1]);
    free(name);
    ae_plugin_slots[index].cmd_fd = command_pipe[1];
    ae_plugin_slots[index].resp_fd = response_pipe[0];
    ae_plugin_slots[index].pid = (int64_t)child;
    ae_plugin_slots[index].used = 1;
    ae_plugin_register_cleanup();
    uint32_t status = 1;
    char *detail = NULL;
    size_t detail_len = 0;
    const int64_t deadline = ae_mono_ms() + ae_plugin_timeout_ms();
    if (ae_plugin_read_reply(response_pipe[0], &status, &detail, &detail_len, deadline) != 0
        || status != 0) {
        const char *message = detail && detail_len > 0 ? detail : "plugin_open: worker did not initialize";
        char copy[256];
        snprintf(copy, sizeof copy, "%s", message);
        free(detail);
        ae_plugin_stop_slot_locked(index, 1);
        ae_plugin_table_release();
        ae_fail_at(copy, line, column);
    }
    ae_plugin_slots[index].manifest = detail;
    ae_plugin_slots[index].manifest_len = detail_len;
    ae_plugin_table_release();
    return (int64_t)(index + 1);
#endif
}

static inline ae_str ae_plugin_call(int64_t handle, ae_str symbol, ae_str input, size_t line, size_t column) {
    ae_plugin_table_acquire();
    const int index = ae_plugin_slot_of(handle);
    if (index < 0) {
        ae_plugin_table_release();
        ae_fail_at("plugin_call on a closed handle", line, column);
    }
    if (symbol.len == 9 && memcmp(symbol.ptr, "@manifest", 9) == 0) {
#ifdef _WIN32
        const char *text = "{\"abi\":1}";
        const size_t length = strlen(text);
#else
        const char *text = ae_plugin_slots[index].manifest ? ae_plugin_slots[index].manifest : "{\"abi\":1}";
        const size_t length = ae_plugin_slots[index].manifest ? ae_plugin_slots[index].manifest_len : strlen(text);
#endif
        ae_str out = ae_str_alloc_copy(text, (int64_t)length);
        ae_plugin_table_release();
        return out;
    }
#ifdef _WIN32
    char *name = ae_plugin_cstr(symbol);
    char *argument = ae_plugin_cstr(input);
    void *raw = GetProcAddress(ae_plugin_slots[index].library, name);
    if (!raw) {
        free(name);
        free(argument);
        ae_plugin_table_release();
        ae_fail_at("plugin_call: the export is missing", line, column);
    }
    typedef const char *(*ae_plugin_entry)(const char *);
    ae_plugin_entry entry = NULL;
    memcpy(&entry, &raw, sizeof entry);
    const char *result = entry(argument);
    if (!result) result = "";
    const size_t length = ae_plugin_text_length(result);
    if (length > AE_PLUGIN_RESULT_LIMIT) {
        free(name);
        free(argument);
        ae_plugin_table_release();
        ae_fail_at("plugin_call: result exceeds 16 MiB", line, column);
    }
    ae_str out = ae_str_alloc_copy(result, (int64_t)length);
    free(name);
    free(argument);
    ae_plugin_table_release();
    return out;
#else
    if (symbol.len < 0 || input.len < 0
        || (uint64_t)symbol.len > AE_PLUGIN_RESULT_LIMIT
        || (uint64_t)input.len > AE_PLUGIN_RESULT_LIMIT) {
        ae_plugin_table_release();
        ae_fail_at("plugin_call: request exceeds 16 MiB", line, column);
    }
    uint32_t request[2];
    request[0] = (uint32_t)symbol.len;
    request[1] = (uint32_t)input.len;
    const int64_t deadline = ae_mono_ms() + ae_plugin_timeout_ms();
    int failed = ae_plugin_write_fd(ae_plugin_slots[index].cmd_fd, request, sizeof request, deadline) != 0;
    if (!failed && symbol.len > 0) {
        failed = ae_plugin_write_fd(ae_plugin_slots[index].cmd_fd, symbol.ptr, (size_t)symbol.len, deadline) != 0;
    }
    if (!failed && input.len > 0) {
        failed = ae_plugin_write_fd(ae_plugin_slots[index].cmd_fd, input.ptr, (size_t)input.len, deadline) != 0;
    }
    uint32_t status = 2;
    char *detail = NULL;
    size_t detail_len = 0;
    if (!failed) {
        failed = ae_plugin_read_reply(ae_plugin_slots[index].resp_fd, &status, &detail, &detail_len, deadline) != 0;
    }
    if (failed || status != 0) {
        const char *message = failed
            ? "plugin_call: the isolated worker terminated or timed out"
            : (detail && detail_len > 0 ? detail : "plugin_call: worker rejected the request");
        char copy[256];
        snprintf(copy, sizeof copy, "%s", message);
        free(detail);
        ae_plugin_stop_slot_locked(index, 1);
        ae_plugin_table_release();
        ae_fail_at(copy, line, column);
    }
    ae_str out = ae_str_alloc_copy(detail ? detail : "", (int64_t)detail_len);
    free(detail);
    ae_plugin_table_release();
    return out;
#endif
}

static inline int64_t ae_plugin_close(int64_t handle, size_t line, size_t column) {
    (void)line;
    (void)column;
    ae_plugin_table_acquire();
    const int index = ae_plugin_slot_of(handle);
    if (index < 0) {
        ae_plugin_table_release();
        return 0;
    }
#ifdef _WIN32
    void *library = ae_plugin_slots[index].library;
    ae_plugin_slots[index].library = NULL;
    ae_plugin_slots[index].used = 0;
    ae_plugin_table_release();
    (void)FreeLibrary(library);
#else
    ae_plugin_stop_slot_locked(index, 0);
    ae_plugin_table_release();
#endif
    return 0;
}

static inline int ae_net_tcp_os_sendto(ae_net_tcp_socket fd, uint32_t addr_host_order, uint16_t port, const char *data, int64_t len) {
    ae_net_tcp_addr address;
    memset(&address, 0, sizeof address);
#ifdef _WIN32
    address.family = 2;
    address.port = (uint16_t)((port >> 8) | (port << 8));
    address.addr = (uint32_t)(((addr_host_order & 0x000000ffu) << 24) | ((addr_host_order & 0x0000ff00u) << 8) | ((addr_host_order & 0x00ff0000u) >> 8) | ((addr_host_order & 0xff000000u) >> 24));
    return ae_net_tcp_os_sendto_fn(fd, data, (int)len, 0, &address, (int)sizeof address);
#else
    address.sin_family = AF_INET;
    address.sin_port = htons(port);
    address.sin_addr.s_addr = htonl(addr_host_order);
    return (int)sendto(fd, data, (size_t)len, 0, (const struct sockaddr *)&address, sizeof address);
#endif
}
static inline int64_t ae_net_tcp_os_recvfrom(ae_net_tcp_socket fd, char *data, int64_t len) {
#ifdef _WIN32
    return (int64_t)ae_net_tcp_os_recvfrom_fn(fd, data, (int)len, 0, NULL, NULL);
#else
    return (int64_t)recvfrom(fd, data, (size_t)len, 0, NULL, NULL);
#endif
}
