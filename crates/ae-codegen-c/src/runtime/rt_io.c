// ADR-0054: every path in the language is UTF-8. The Windows CRT decodes a
// narrow path with the ANSI code page, so a path the code page cannot
// represent (a Chinese directory, an emoji) cannot be opened through `fopen`
// or `stat`. These wrappers widen the UTF-8 path to UTF-16 and call the
// wide-character entry point; on POSIX they are the plain calls.
#ifdef _WIN32
// fopen modes: the wide entry point takes wchar_t literals, the POSIX
// macro passes narrow ones straight to fopen (GCC 14 rejects the wide
// form as an incompatible pointer, so the mode travels through a macro
// instead of a spelled literal).
#define AE_FMODE_RB L"rb"
#define AE_FMODE_WB L"wb"
#define AE_FMODE_AB L"ab"
extern __declspec(dllimport) int MultiByteToWideChar(unsigned int codepage, unsigned long flags, const char *text, int length, wchar_t *out, int capacity);
extern __declspec(dllimport) int WideCharToMultiByte(unsigned int codepage, unsigned long flags, const wchar_t *wide, int length, char *narrow, int bytes, const char *default_char, int *used_default);
static inline wchar_t *ae_path_wide(ae_str path) {
    // CP_UTF8 is 65001. One extra unit for the terminator; the caller frees.
    const int units = MultiByteToWideChar(65001, 0, path.ptr, (int)path.len, NULL, 0);
    if (units < 0) return NULL;
    wchar_t *wide = (wchar_t *)malloc(((size_t)units + 1) * sizeof(wchar_t));
    if (!wide) return NULL;
    if (units > 0 && MultiByteToWideChar(65001, 0, path.ptr, (int)path.len, wide, units) != units) {
        free(wide);
        return NULL;
    }
    wide[units] = 0;
    return wide;
}
static inline FILE *ae_path_fopen(ae_str path, const wchar_t *mode) {
    wchar_t *wide = ae_path_wide(path);
    if (!wide) { errno = EINVAL; return NULL; }
    FILE *file = _wfopen(wide, mode);
    free(wide);
    return file;
}
static inline int ae_path_stat(ae_str path, struct _stat64 *info) {
    wchar_t *wide = ae_path_wide(path);
    if (!wide) { errno = EINVAL; return -1; }
    const int status = _wstat64(wide, info);
    free(wide);
    return status;
}
static inline int ae_path_rename(ae_str from, ae_str to) {
    extern int MoveFileExW(const wchar_t *from, const wchar_t *to, unsigned long flags);
    extern unsigned long GetLastError(void);
    wchar_t *wide_from = ae_path_wide(from);
    wchar_t *wide_to = ae_path_wide(to);
    int status = 0;
    if (wide_from && wide_to) {
        // WRITE_THROUGH makes the replacement durable before the call returns.
        if (!MoveFileExW(wide_from, wide_to, 0x1ul | 0x8ul)) {
            const unsigned long error = GetLastError();
            errno = error == 2ul || error == 3ul ? ENOENT : error == 5ul || error == 32ul ? EACCES : EIO;
            status = -1;
        }
    } else {
        errno = EINVAL;
        status = -1;
    }
    free(wide_from);
    free(wide_to);
    return status;
}
static inline int ae_path_remove(ae_str path) {
    wchar_t *wide = ae_path_wide(path);
    if (!wide) { errno = EINVAL; return -1; }
    const int status = _wremove(wide);
    free(wide);
    return status;
}
static inline int ae_path_rmdir(ae_str path) {
    wchar_t *wide = ae_path_wide(path);
    if (!wide) { errno = EINVAL; return -1; }
    const int status = _wrmdir(wide);
    free(wide);
    return status;
}
static inline int ae_path_mkdir(ae_str path) {
    wchar_t *wide = ae_path_wide(path);
    if (!wide) { errno = EINVAL; return -1; }
    const int status = _wmkdir(wide);
    free(wide);
    return status;
}
static inline int ae_path_chdir(ae_str path) {
    wchar_t *wide = ae_path_wide(path);
    if (!wide) { errno = EINVAL; return -1; }
    const int status = _wchdir(wide);
    free(wide);
    return status;
}
#define ae_path_stat_local(info) struct _stat64 info
#else
#define ae_path_fopen(path, mode) fopen((path).ptr, mode)
#define ae_path_stat(path, info) stat((path).ptr, info)
#define ae_path_remove(path) remove((path).ptr)
#define ae_path_rmdir(path) rmdir((path).ptr)
#define ae_path_mkdir(path) mkdir((path).ptr, 0777)
#define ae_path_chdir(path) chdir((path).ptr)
#define ae_path_stat_local(info) struct stat info
#define AE_FMODE_RB "rb"
#define AE_FMODE_WB "wb"
#define AE_FMODE_AB "ab"
static inline int ae_path_rename(ae_str from, ae_str to) {
    char *source = (char *)malloc((size_t)from.len + 1u);
    char *target = (char *)malloc((size_t)to.len + 1u);
    if (!source || !target) {
        free(source);
        free(target);
        errno = ENOMEM;
        return -1;
    }
    memcpy(source, from.ptr, (size_t)from.len);
    source[from.len] = 0;
    memcpy(target, to.ptr, (size_t)to.len);
    target[to.len] = 0;
    const int status = rename(source, target);
    free(source);
    if (status != 0) {
        free(target);
        return -1;
    }
    int64_t slash = to.len;
    while (slash > 0 && to.ptr[slash - 1] != '/' && to.ptr[slash - 1] != '\\') slash--;
    const char *directory = ".";
    char *parent = NULL;
    if (slash > 0) {
        int64_t end = slash > 1 ? slash - 1 : slash;
        parent = (char *)malloc((size_t)end + 1u);
        if (parent) {
            memcpy(parent, to.ptr, (size_t)end);
            parent[end] = 0;
            directory = parent;
        }
    }
    const int dirfd = open(directory, O_RDONLY);
    if (dirfd >= 0) {
        (void)fsync(dirfd);
        (void)close(dirfd);
    }
    free(parent);
    free(target);
    return 0;
}
#endif
typedef struct { int64_t status; ae_str text; ae_str error; } ae_read_result;
static inline ae_str ae_io_error(void) {
    const char *text = strerror(errno);
    if (!text) text = "I/O error";
    return ae_str_alloc_copy(text, (int64_t)strlen(text));
}
static inline int ae_file_sync(FILE *file) {
    if (fflush(file) != 0) return -1;
#ifdef _WIN32
    return _commit(_fileno(file));
#else
    return fsync(fileno(file));
#endif
}
static inline ae_read_result ae_try_read_file_value(ae_str path) {
    ae_read_result out;
    out.status = 0;
    out.text = ae_str_from_parts("", 0, false);
    out.error = ae_str_from_parts("", 0, false);
    FILE *file = ae_path_fopen(path, AE_FMODE_RB);
    if (!file) {
        out.status = 1;
        out.error = ae_io_error();
        return out;
    }
    if (fseek(file, 0, SEEK_END) != 0) {
        fclose(file);
        out.status = 1;
        out.error = ae_io_error();
        return out;
    }
    const long size = ftell(file);
    if (size < 0) {
        fclose(file);
        out.status = 1;
        out.error = ae_io_error();
        return out;
    }
    rewind(file);
    // The first arm catches Linux directories: opening one for reading
    // succeeds, and ftell then reports LONG_MAX. A failed allocation is the
    // try-form's own error, never a trap — the caller asked for a result, not
    // for the process to end.
    if ((uint64_t)size >= (uint64_t)INT64_MAX || SIZE_MAX - (size_t)size < 1u) {
        fclose(file);
        out.status = 1;
        out.error = ae_str_alloc_copy("out of memory", 13);
        return out;
    }
    char *buffer = ae_alloc_try((size_t)size + 1u);
    if (!buffer) {
        fclose(file);
        out.status = 1;
        out.error = ae_str_alloc_copy("out of memory", 13);
        return out;
    }
    const size_t got = fread(buffer, 1, (size_t)size, file);
    fclose(file);
    if (got != (size_t)size) {
        free(buffer);
        out.status = 1;
        out.error = ae_io_error();
        return out;
    }
    buffer[size] = 0;
    out.text = ae_str_from_parts(buffer, (int64_t)size, true);
    return out;
}
// Bounded binary reads: seek to `offset`, read up to `limit` i64 bytes. The
// `_into` form reports failures through its return value (NULL on success) so
// the try-form builds an Ok/Err enum instead of terminating; the caller
// releases the partially-read vector when the return is not NULL.
static inline const char *ae_read_file_bytes_into(ae_str path, int64_t offset, int64_t limit, ae_vec *result) {
    *result = ae_vec_new(sizeof(int64_t), NULL);
    if (offset < 0) return "negative file read offset";
    if (limit < 0) return "negative file read limit";
    FILE *file = ae_path_fopen(path, AE_FMODE_RB);
    if (!file) return "cannot open file";
#ifdef _WIN32
    const bool seek_failed = _fseeki64(file, offset, SEEK_SET) != 0;
#else
    const bool seek_failed = offset > LONG_MAX || fseek(file, (long)offset, SEEK_SET) != 0;
#endif
    if (seek_failed) {
        fclose(file);
        return "cannot seek file";
    }
    ae_vec out = ae_vec_new(sizeof(int64_t), NULL);
    const char *failure = NULL;
    int64_t remaining = limit;
    unsigned char buffer[4096];
    while (remaining > 0) {
        size_t want = sizeof(buffer);
        if ((int64_t)want > remaining) want = (size_t)remaining;
        size_t read = fread(buffer, 1, want, file);
        for (size_t i = 0; i < read; i++) {
            int64_t byte = buffer[i];
            ae_vec_push(&out, &byte);
        }
        remaining -= (int64_t)read;
        if (read < want) { break; }
    }
    if (ferror(file)) failure = "cannot read file";
    fclose(file);
    if (failure) { ae_vec_release(&out); return failure; }
    *result = out;
    return NULL;
}
static inline ae_vec ae_read_file_bytes_value(ae_str path, int64_t offset, int64_t limit, size_t line, size_t column) {
    ae_vec out;
    const char *failure = ae_read_file_bytes_into(path, offset, limit, &out);
    if (failure) ae_fail_at(failure, line, column);
    return out;
}
static inline ae_read_result ae_try_read_stdin_value(void) {
    ae_read_result out;
    out.status = 0;
    out.error = ae_str_from_parts("", 0, false);
#ifdef _WIN32
    // Windows starts standard input in text mode, which would turn CRLF into
    // LF and make the byte count platform-dependent; the descriptor is
    // switched to binary so the program sees exactly the bytes it was given.
    _setmode(_fileno(stdin), _O_BINARY);
#endif
    size_t capacity = 8192;
    size_t length = 0;
    char *buffer = (char *)malloc(capacity);
    if (!buffer) ae_trap("out of memory");
    errno = 0;
    for (;;) {
        if (length == capacity) {
            capacity *= 2;
            char *grown = (char *)realloc(buffer, capacity);
            if (!grown) {
                free(buffer);
                ae_trap("out of memory");
            }
            buffer = grown;
        }
        const size_t got = fread(buffer + length, 1, capacity - length, stdin);
        length += got;
        if (got == 0) {
            if (ferror(stdin)) {
                free(buffer);
                out.status = 1;
                out.text = ae_str_from_parts("", 0, false);
                out.error = ae_io_error();
                return out;
            }
            break;
        }
    }
    buffer[length] = 0;
    out.text = ae_str_from_parts(buffer, (int64_t)length, true);
    return out;
}
static inline ae_read_result ae_try_read_stdin_line_value(void) {
    ae_read_result out;
    out.status = 0;
    out.error = ae_str_from_parts("", 0, false);
#ifdef _WIN32
    _setmode(_fileno(stdin), _O_BINARY);
#endif
    size_t capacity = 256;
    size_t length = 0;
    char *buffer = (char *)malloc(capacity);
    if (!buffer) ae_trap("out of memory");
    bool saw_any = false;
    errno = 0;
    for (;;) {
        if (length + 1 == capacity) {
            capacity *= 2;
            char *grown = (char *)realloc(buffer, capacity);
            if (!grown) {
                free(buffer);
                ae_trap("out of memory");
            }
            buffer = grown;
        }
        const int ch = fgetc(stdin);
        if (ch == EOF) {
            if (ferror(stdin)) {
                free(buffer);
                out.status = 1;
                out.text = ae_str_from_parts("", 0, false);
                out.error = ae_io_error();
                return out;
            }
            if (!saw_any) {
                free(buffer);
                out.status = 1;
                out.text = ae_str_from_parts("", 0, false);
                out.error = ae_str_from_parts("end of input", 12, false);
                return out;
            }
            break;
        }
        saw_any = true;
        if (ch == '\n') break;
        buffer[length++] = (char)ch;
    }
    if (length > 0 && buffer[length - 1] == '\r') length--;
    buffer[length] = 0;
    out.text = ae_str_from_parts(buffer, (int64_t)length, true);
    return out;
}
static inline ae_str ae_read_file_value(ae_str path, size_t line, size_t column) {
    ae_read_result out = ae_try_read_file_value(path);
    if (out.status != 0) {
        ae_str_release(&out.text);
        ae_str_release(&out.error);
        ae_fail_at("cannot read file", line, column);
    }
    ae_str_release(&out.error);
    return out.text;
}
static inline int64_t ae_write_file_value(ae_str path, ae_str content, size_t line, size_t column) {
    FILE *file = ae_path_fopen(path, AE_FMODE_WB);
    if (!file) ae_fail_at("cannot write file", line, column);
    const size_t written = fwrite(content.ptr, 1, (size_t)content.len, file);
    const int synced = ae_file_sync(file);
    if (fclose(file) != 0 || synced != 0 || written != (size_t)content.len) {
        ae_fail_at("cannot write file", line, column);
    }
    return (int64_t)written;
}
static inline int64_t ae_append_file_value(ae_str path, ae_str content, size_t line, size_t column) {
    FILE *file = ae_path_fopen(path, AE_FMODE_AB);
    if (!file) ae_fail_at("cannot append file", line, column);
    const size_t written = fwrite(content.ptr, 1, (size_t)content.len, file);
    const int synced = ae_file_sync(file);
    if (fclose(file) != 0 || synced != 0 || written != (size_t)content.len) {
        ae_fail_at("cannot append file", line, column);
    }
    return (int64_t)written;
}
static inline bool ae_is_separator(char c) { return c == '/' || c == '\\'; }
typedef struct { int64_t status; int64_t written; ae_str error; } ae_write_result;
static inline ae_write_result ae_try_write_file_value(ae_str path, ae_str content) {
    ae_write_result out;
    out.status = 0;
    out.written = 0;
    out.error = ae_str_from_parts("", 0, false);
    FILE *file = ae_path_fopen(path, AE_FMODE_WB);
    if (!file) {
        out.status = 1;
        out.error = ae_io_error();
        return out;
    }
    const size_t written = fwrite(content.ptr, 1, (size_t)content.len, file);
    const int synced = ae_file_sync(file);
    if (fclose(file) != 0 || synced != 0 || written != (size_t)content.len) {
        out.status = 1;
        out.error = ae_io_error();
        return out;
    }
    out.written = (int64_t)written;
    return out;
}
static inline bool ae_path_is_absolute(ae_str path) {
    if (path.len == 0) return false;
    if (ae_is_separator(path.ptr[0])) return true;
    return path.len >= 2 && path.ptr[1] == ':';
}
static inline ae_str ae_path_join_value(ae_str dir, ae_str name) {
    if (name.len == 0) return ae_str_alloc_copy(dir.ptr, dir.len);
    if (dir.len == 0) return ae_str_alloc_copy(name.ptr, name.len);
    if (ae_path_is_absolute(name)) return ae_str_alloc_copy(name.ptr, name.len);
    const bool separated = ae_is_separator(dir.ptr[dir.len - 1]);
    const int64_t total = dir.len + name.len + (separated ? 0 : 1);
    char *buffer = ae_str_alloc(total);
    memcpy(buffer, dir.ptr, (size_t)dir.len);
    int64_t at = dir.len;
    if (!separated) buffer[at++] = '/';
    memcpy(buffer + at, name.ptr, (size_t)name.len);
    buffer[total] = 0;
    return ae_str_from_parts(buffer, total, true);
}
static inline ae_str ae_path_name_value(ae_str path) {
    int64_t end = path.len;
    while (end > 1 && ae_is_separator(path.ptr[end - 1])) end--;
    int64_t start = end;
    while (start > 0 && !ae_is_separator(path.ptr[start - 1])) start--;
    if (start == end) return ae_str_alloc_copy(path.ptr, end);
    return ae_str_alloc_copy(path.ptr + start, end - start);
}
static inline ae_str ae_path_parent_value(ae_str path) {
    int64_t end = path.len;
    while (end > 1 && ae_is_separator(path.ptr[end - 1])) end--;
    int64_t at = end;
    while (at > 0 && !ae_is_separator(path.ptr[at - 1])) at--;
    if (at == 0) return ae_str_alloc_copy("", 0);
    int64_t stop = at;
    while (stop > 1 && ae_is_separator(path.ptr[stop - 1])) stop--;
    if (stop == 2 && path.ptr[1] == ':' && at > stop) stop = at;
    if (stop == 1 && ae_is_separator(path.ptr[0])) stop = 1;
    return ae_str_alloc_copy(path.ptr, stop);
}
static inline bool ae_path_exists_value(ae_str path) {
    ae_path_stat_local(info);
    return ae_path_stat(path, &info) == 0;
}
static inline bool ae_path_is_dir_value(ae_str path) {
    ae_path_stat_local(info);
    if (ae_path_stat(path, &info) != 0) return false;
#ifdef _WIN32
    return (info.st_mode & _S_IFDIR) != 0;
#else
    return S_ISDIR(info.st_mode);
#endif
}

// Directory listing, metadata and the mutation family. Results use small
// status structs so the emitter can build DirResult/FileResult/StatusResult.
static inline int ae_name_compare(const void *a, const void *b) {
    const ae_str x = *(const ae_str *)a;
    const ae_str y = *(const ae_str *)b;
    const int64_t common = x.len < y.len ? x.len : y.len;
    const int order = common > 0 ? memcmp(x.ptr, y.ptr, (size_t)common) : 0;
    if (order != 0) return order;
    return (x.len > y.len) - (x.len < y.len);
}
typedef struct { int64_t status; ae_vec names; ae_str error; } ae_dir_result;
static inline ae_dir_result ae_try_list_dir_value(ae_str path) {
    ae_dir_result out;
    out.status = 0;
    out.error = ae_str_from_parts("", 0, false);
    out.names = ae_vec_new((int64_t)sizeof(ae_str), ae_str_release_elem);
    ae_str pattern = ae_path_join_value(path, ae_str_from_parts("*", 1, false));
#ifdef _WIN32
    struct _wfinddata_t entry;
    wchar_t *wide_pattern = ae_path_wide(pattern);
    if (!wide_pattern) {
        out.status = 1;
        out.error = ae_io_error();
        ae_str_release(&pattern);
        return out;
    }
    intptr_t walk = _wfindfirst(wide_pattern, &entry);
    free(wide_pattern);
    if (walk == -1) {
        out.status = 1;
        out.error = ae_io_error();
        ae_str_release(&pattern);
        return out;
    }
    do {
        if (wcscmp(entry.name, L".") == 0 || wcscmp(entry.name, L"..") == 0) continue;
        // The entry name is UTF-16; the language stores UTF-8.
        const int bytes = WideCharToMultiByte(65001, 0, entry.name, -1, NULL, 0, NULL, NULL);
        if (bytes <= 0) continue;
        char *narrow = (char *)malloc((size_t)bytes);
        if (!narrow) { out.status = 1; out.error = ae_io_error(); break; }
        WideCharToMultiByte(65001, 0, entry.name, -1, narrow, bytes, NULL, NULL);
        ae_str name = ae_str_from_parts(narrow, (int64_t)(bytes - 1), true);
        ae_vec_push(&out.names, &name);
    } while (_wfindnext(walk, &entry) == 0);
    _findclose(walk);
#else
    DIR *walk = opendir(path.ptr);
    if (!walk) {
        out.status = 1;
        out.error = ae_io_error();
        ae_str_release(&pattern);
        return out;
    }
    struct dirent *entry;
    while ((entry = readdir(walk)) != NULL) {
        if (strcmp(entry->d_name, ".") == 0 || strcmp(entry->d_name, "..") == 0) continue;
        ae_str name = ae_str_alloc_copy(entry->d_name, (int64_t)strlen(entry->d_name));
        ae_vec_push(&out.names, &name);
    }
    closedir(walk);
#endif
    ae_str_release(&pattern);
    if (out.names.len > 1) {
        qsort(out.names.data, (size_t)out.names.len, sizeof(ae_str), ae_name_compare);
    }
    return out;
}
typedef struct {
    int64_t status;
    int64_t size;
    int64_t mtime;
    bool is_dir;
    ae_str error;
} ae_file_info_result;
static inline ae_file_info_result ae_try_file_info_value(ae_str path) {
    ae_file_info_result out;
    out.status = 0;
    out.size = 0;
    out.mtime = 0;
    out.is_dir = false;
    out.error = ae_str_from_parts("", 0, false);
    errno = 0;
    ae_path_stat_local(info);
    if (ae_path_stat(path, &info) != 0) {
        out.status = 1;
        out.error = ae_io_error();
        return out;
    }
    out.size = (int64_t)info.st_size;
    out.mtime = (int64_t)info.st_mtime;
#ifdef _WIN32
    out.is_dir = (info.st_mode & _S_IFDIR) != 0;
#else
    out.is_dir = S_ISDIR(info.st_mode);
#endif
    return out;
}
typedef struct { int64_t status; ae_str error; } ae_status_result;
static inline ae_status_result ae_status_ok_value(void) {
    ae_status_result out;
    out.status = 0;
    out.error = ae_str_from_parts("", 0, false);
    return out;
}
static inline ae_status_result ae_status_fail_value(ae_str error) {
    ae_status_result out;
    out.status = 1;
    out.error = error;
    return out;
}
static inline ae_status_result ae_try_copy_file_value(ae_str from, ae_str to) {
    errno = 0;
    FILE *source = ae_path_fopen(from, AE_FMODE_RB);
    if (!source) return ae_status_fail_value(ae_io_error());
    FILE *target = ae_path_fopen(to, AE_FMODE_WB);
    if (!target) {
        fclose(source);
        return ae_status_fail_value(ae_io_error());
    }
    bool failed = false;
    char buffer[65536];
    size_t read = 0;
    while ((read = fread(buffer, 1, sizeof buffer, source)) > 0) {
        if (fwrite(buffer, 1, read, target) != read) {
            failed = true;
            break;
        }
    }
    if (!failed && ferror(source)) failed = true;
    if (fclose(source) != 0 && !failed) failed = true;
    if (fclose(target) != 0 && !failed) failed = true;
    if (failed) return ae_status_fail_value(ae_io_error());
    return ae_status_ok_value();
}

// Symbolic links as text: the target of a link, a canonical path, and link
// creation. The POSIX calls work on the NUL-terminated copy; Windows reads the
// reparse point the link is stored as.
#ifdef _WIN32
extern void *CreateFileW(const wchar_t *path, unsigned long access, unsigned long share, void *security, unsigned long disposition, unsigned long flags, void *template_file);
extern int CloseHandle(void *handle);
extern int DeviceIoControl(void *device, unsigned long code, void *in, unsigned long in_size, void *out, unsigned long out_size, unsigned long *returned, void *overlapped);
extern unsigned long GetFinalPathNameByHandleW(void *handle, wchar_t *path, unsigned long capacity, unsigned long flags);
extern unsigned char CreateSymbolicLinkW(const wchar_t *link, const wchar_t *target, unsigned long flags);
extern unsigned long GetLastError(void);
#endif

static inline char *ae_path_narrow(ae_str path) {
    char *narrow = (char *)ae_alloc_try((size_t)path.len + 1u);
    if (!narrow) return NULL;
    memcpy(narrow, path.ptr, (size_t)path.len);
    narrow[path.len] = 0;
    return narrow;
}

static inline ae_read_result ae_try_read_link_value(ae_str path) {
    ae_read_result out;
    out.status = 1;
    out.text = ae_str_from_parts("", 0, false);
    out.error = ae_str_from_parts("", 0, false);
#ifndef _WIN32
    char *narrow = ae_path_narrow(path);
    if (!narrow) { out.error = ae_str_from_parts("out of memory", 13, false); return out; }
    size_t capacity = 256;
    for (;;) {
        char *buffer = (char *)malloc(capacity);
        if (!buffer) {
            free(narrow);
            out.error = ae_str_from_parts("out of memory", 13, false);
            return out;
        }
        const ssize_t length = readlink(narrow, buffer, capacity);
        if (length < 0) {
            free(buffer);
            free(narrow);
            out.error = ae_io_error();
            return out;
        }
        if ((size_t)length < capacity) {
            buffer[length] = 0;
            free(narrow);
            out.status = 0;
            out.text = ae_str_from_parts(buffer, (int64_t)length, true);
            return out;
        }
        free(buffer);
        if (capacity >= 1048576u) {
            free(narrow);
            out.error = ae_str_from_parts("symbolic link target is too long", 32, false);
            return out;
        }
        capacity *= 2;
    }
#else
    wchar_t *wide = ae_path_wide(path);
    if (!wide) { out.error = ae_str_from_parts("invalid path", 12, false); return out; }
    void *handle = CreateFileW(wide, 0x80000000ul, 0x7ul, NULL, 3ul, 0x02200000ul, NULL);
    free(wide);
    if (handle == (void *)-1) { out.error = ae_io_error(); return out; }
    unsigned long capacity = 16384;
    unsigned char *buffer = NULL;
    unsigned long got = 0;
    for (;;) {
        unsigned char *grown = (unsigned char *)realloc(buffer, capacity);
        if (!grown) {
            free(buffer);
            CloseHandle(handle);
            out.error = ae_str_from_parts("out of memory", 13, false);
            return out;
        }
        buffer = grown;
        got = 0;
        if (DeviceIoControl(handle, 0x000900A4ul, NULL, 0, buffer, capacity, &got, NULL)) break;
        if (GetLastError() == 234ul && capacity < 1048576ul) {
            capacity = got > capacity ? got : capacity * 2u;
            continue;
        }
        free(buffer);
        CloseHandle(handle);
        out.error = ae_io_error();
        return out;
    }
    CloseHandle(handle);
    if (got < 16) {
        free(buffer);
        out.error = ae_str_from_parts("invalid symbolic link reparse data", 37, false);
        return out;
    }
    unsigned long tag = 0;
    memcpy(&tag, buffer, 4);
    if (tag != 0xA000000Cu && tag != 0x80000003u) {
        free(buffer);
        out.error = ae_str_from_parts("not a symbolic link", 19, false);
        return out;
    }
    unsigned short sub_off = 0, sub_len = 0, print_off = 0, print_len = 0;
    memcpy(&sub_off, buffer + 8, 2);
    memcpy(&sub_len, buffer + 10, 2);
    memcpy(&print_off, buffer + 12, 2);
    memcpy(&print_len, buffer + 14, 2);
    const size_t path_at = tag == 0xA000000Cu ? 20u : 16u;
    if (got < path_at) {
        free(buffer);
        out.error = ae_str_from_parts("invalid symbolic link reparse data", 37, false);
        return out;
    }
    const size_t text_bytes = (size_t)got - path_at;
    const size_t chosen_off = print_len > 0 ? (size_t)print_off : (size_t)sub_off;
    const size_t chosen_len = print_len > 0 ? (size_t)print_len : (size_t)sub_len;
    if ((chosen_off & 1u) != 0 || (chosen_len & 1u) != 0
        || chosen_off > text_bytes || chosen_len > text_bytes - chosen_off) {
        free(buffer);
        out.error = ae_str_from_parts("invalid symbolic link reparse data", 37, false);
        return out;
    }
    const wchar_t *text = (const wchar_t *)(buffer + path_at);
    const wchar_t *chosen = text + chosen_off / 2;
    int chars = (int)(chosen_len / 2);
    int bytes = WideCharToMultiByte(65001, 0, chosen, chars, NULL, 0, NULL, NULL);
    if (bytes <= 0) { free(buffer); out.error = ae_io_error(); return out; }
    char *narrow = ae_str_alloc(bytes);
    WideCharToMultiByte(65001, 0, chosen, chars, narrow, bytes, NULL, NULL);
    free(buffer);
    out.status = 0;
    out.text = ae_str_from_parts(narrow, bytes, true);
    return out;
#endif
}

static inline ae_read_result ae_try_real_path_value(ae_str path) {
    ae_read_result out;
    out.status = 1;
    out.text = ae_str_from_parts("", 0, false);
    out.error = ae_str_from_parts("", 0, false);
#ifndef _WIN32
    char *narrow = ae_path_narrow(path);
    if (!narrow) { out.error = ae_str_from_parts("out of memory", 13, false); return out; }
    char *resolved = realpath(narrow, NULL);
    free(narrow);
    if (!resolved) {
        out.error = ae_io_error();
        return out;
    }
    const int64_t length = (int64_t)strlen(resolved);
    char *copy = ae_str_alloc(length);
    memcpy(copy, resolved, (size_t)length);
    free(resolved);
    out.status = 0;
    out.text = ae_str_from_parts(copy, length, true);
    return out;
#else
    wchar_t *wide = ae_path_wide(path);
    if (!wide) { out.error = ae_str_from_parts("invalid path", 12, false); return out; }
    void *handle = CreateFileW(wide, 0x80000000ul, 0x7ul, NULL, 3ul, 0x02000000ul, NULL);
    free(wide);
    if (handle == (void *)-1) { out.error = ae_io_error(); return out; }
    unsigned long capacity = GetFinalPathNameByHandleW(handle, NULL, 0, 0);
    if (capacity == 0 || capacity >= 1048576ul) {
        CloseHandle(handle);
        out.error = ae_io_error();
        return out;
    }
    wchar_t *resolved = (wchar_t *)malloc(((size_t)capacity + 1u) * sizeof(wchar_t));
    if (!resolved) {
        CloseHandle(handle);
        out.error = ae_str_from_parts("out of memory", 13, false);
        return out;
    }
    unsigned long length = GetFinalPathNameByHandleW(handle, resolved, capacity + 1u, 0);
    CloseHandle(handle);
    if (length == 0 || length > capacity) { free(resolved); out.error = ae_io_error(); return out; }
    unsigned long start = 0;
    if (length >= 4 && resolved[0] == L'\\' && resolved[1] == L'\\' && resolved[2] == L'?' && resolved[3] == L'\\') start = 4;
    int bytes = WideCharToMultiByte(65001, 0, resolved + start, (int)(length - start), NULL, 0, NULL, NULL);
    if (bytes < 0) { free(resolved); out.error = ae_io_error(); return out; }
    char *narrow = ae_str_alloc(bytes);
    WideCharToMultiByte(65001, 0, resolved + start, (int)(length - start), narrow, bytes, NULL, NULL);
    free(resolved);
    out.status = 0;
    out.text = ae_str_from_parts(narrow, bytes, true);
    return out;
#endif
}

static inline ae_status_result ae_try_symlink_value(ae_str target, ae_str link) {
#ifndef _WIN32
    char *from = ae_path_narrow(target);
    char *to = ae_path_narrow(link);
    if (!from || !to) {
        free(from);
        free(to);
        return ae_status_fail_value(ae_str_from_parts("out of memory", 13, false));
    }
    errno = 0;
    const int status = symlink(from, to);
    free(from);
    free(to);
    if (status != 0) return ae_status_fail_value(ae_io_error());
    return ae_status_ok_value();
#else
    wchar_t *from = ae_path_wide(target);
    wchar_t *to = ae_path_wide(link);
    if (!from || !to) {
        free(from);
        free(to);
        return ae_status_fail_value(ae_str_from_parts("invalid path", 12, false));
    }
    // ALLOW_UNPRIVILEGED_CREATE when the OS supports it; directory targets
    // additionally require SYMBOLIC_LINK_FLAG_DIRECTORY.
    unsigned long flags = (ae_path_is_dir_value(target) ? 0x1ul : 0ul) | 0x2ul;
    unsigned char created = CreateSymbolicLinkW(to, from, flags);
    if (!created) created = CreateSymbolicLinkW(to, from, flags & ~0x2ul);
    free(from);
    free(to);
    if (!created) {
        if (GetLastError() == 1314ul) return ae_status_fail_value(ae_str_from_parts("symlink privilege not held", 26, false));
        return ae_status_fail_value(ae_io_error());
    }
    return ae_status_ok_value();
#endif
}

static inline ae_write_result ae_try_append_file_value(ae_str path, ae_str content) {
    // Appending reports the byte count like writing does: the language's
    // `try_append_file` returns a WriteResult, not a payload-less status.
    ae_write_result out;
    out.status = 0;
    out.written = 0;
    out.error = ae_str_from_parts("", 0, false);
    errno = 0;
    FILE *file = ae_path_fopen(path, AE_FMODE_AB);
    if (!file) {
        out.status = 1;
        out.error = ae_io_error();
        return out;
    }
    const size_t written = fwrite(content.ptr, 1, (size_t)content.len, file);
    const int synced = ae_file_sync(file);
    if (fclose(file) != 0 || synced != 0 || written != (size_t)content.len) {
        out.status = 1;
        out.error = ae_io_error();
        return out;
    }
    out.written = (int64_t)written;
    return out;
}
static inline ae_status_result ae_try_rename_path_value(ae_str from, ae_str to) {
    errno = 0;
    if (ae_path_rename(from, to) != 0) return ae_status_fail_value(ae_io_error());
    return ae_status_ok_value();
}
static inline ae_status_result ae_try_remove_file_value(ae_str path) {
    if (ae_path_is_dir_value(path)) {
        return ae_status_fail_value(ae_str_alloc_copy(
            "cannot remove a directory with try_remove_file",
            (int64_t)strlen("cannot remove a directory with try_remove_file")
        ));
    }
    errno = 0;
    if (ae_path_remove(path) != 0) return ae_status_fail_value(ae_io_error());
    return ae_status_ok_value();
}
static inline ae_status_result ae_try_remove_dir_value(ae_str path) {
    errno = 0;
    if (ae_path_rmdir(path) != 0) return ae_status_fail_value(ae_io_error());
    return ae_status_ok_value();
}
static inline ae_read_result ae_try_env_value(ae_str name) {
    ae_read_result out;
    out.status = 0;
    out.text = ae_str_from_parts("", 0, false);
    out.error = ae_str_from_parts("", 0, false);
    // An empty name is a caller mistake, not a missing variable; `getenv("")`
    // would otherwise report the same "not set" as a real absence.
    if (name.len == 0) {
        out.status = 1;
        out.error = ae_str_alloc_copy("variable name is empty", (int64_t)strlen("variable name is empty"));
        return out;
    }
    const char *value = getenv(name.ptr);
    if (!value) {
        out.status = 1;
        out.error = ae_str_alloc_copy("variable not set", (int64_t)strlen("variable not set"));
        return out;
    }
    // A variable that exists but holds nothing is a value, not an error.
    out.text = ae_str_alloc_copy(value, (int64_t)strlen(value));
    return out;
}
static inline ae_read_result ae_try_cwd_value(void) {
    ae_read_result out;
    out.status = 0;
    out.error = ae_str_from_parts("", 0, false);
#ifdef _WIN32
    // The working directory is read through the wide entry point: the narrow
    // `_getcwd` hands back ANSI-code-page bytes, so a directory the code page
    // cannot represent arrives mangled and every later stat on it fails.
    extern __declspec(dllimport) unsigned long GetCurrentDirectoryW(unsigned long length, wchar_t *buffer);
    const unsigned long needed = GetCurrentDirectoryW(0, NULL);
    if (needed == 0) {
        out.status = 1;
        out.error = ae_io_error();
        return out;
    }
    wchar_t *wide = (wchar_t *)malloc((size_t)needed * sizeof(wchar_t));
    if (!wide) ae_trap("out of memory");
    const unsigned long length = GetCurrentDirectoryW(needed, wide);
    if (length == 0 || length >= needed) {
        free(wide);
        out.status = 1;
        out.error = ae_io_error();
        return out;
    }
    const int bytes = WideCharToMultiByte(65001, 0, wide, (int)length, NULL, 0, NULL, NULL);
    if (bytes <= 0) {
        free(wide);
        out.status = 1;
        out.error = ae_io_error();
        return out;
    }
    char *buffer = (char *)malloc((size_t)bytes + 1u);
    if (!buffer) {
        free(wide);
        ae_trap("out of memory");
    }
    WideCharToMultiByte(65001, 0, wide, (int)length, buffer, bytes, NULL, NULL);
    free(wide);
    const int64_t got = bytes;
#else
    size_t capacity = 256;
    char *buffer = (char *)malloc(capacity);
    if (!buffer) ae_trap("out of memory");
    int64_t got = 0;
    for (;;) {
        if (getcwd(buffer, capacity)) {
            got = (int64_t)strlen(buffer);
            break;
        }
        if (errno != ERANGE || capacity > ((size_t)-1) / 2) {
            free(buffer);
            out.status = 1;
            out.error = ae_io_error();
            return out;
        }
        capacity *= 2;
        char *grown = (char *)realloc(buffer, capacity);
        if (!grown) {
            free(buffer);
            ae_trap("out of memory");
        }
        buffer = grown;
    }
#endif
    // Unify separators so path_join and friends see one form.
    for (int64_t i = 0; i < got; i++) {
        if (buffer[i] == '\\') buffer[i] = '/';
    }
    buffer[got] = 0;
    out.text = ae_str_from_parts(buffer, got, true);
    return out;
}
static inline int64_t ae_now_s(void) { return (int64_t)time(NULL); }
static inline int64_t ae_now_ms(void) {
#ifdef _WIN32
    struct { unsigned long low; unsigned long high; } file_time;
    extern void GetSystemTimeAsFileTime(void *);
    GetSystemTimeAsFileTime(&file_time);
    const uint64_t ticks = ((uint64_t)file_time.high << 32) | (uint64_t)file_time.low;
    return (int64_t)(ticks / UINT64_C(10000) - UINT64_C(11644473600000));
#else
    struct timespec ts;
    timespec_get(&ts, TIME_UTC);
    return (int64_t)ts.tv_sec * 1000 + ts.tv_nsec / 1000000;
#endif
}
static inline int64_t ae_mono_ms(void) {
#ifdef _WIN32
    extern unsigned long long __stdcall GetTickCount64(void);
    return (int64_t)GetTickCount64();
#else
    struct timespec ts;
    if (clock_gettime(CLOCK_MONOTONIC, &ts) != 0) return 0;
    return (int64_t)ts.tv_sec * 1000 + (int64_t)(ts.tv_nsec / 1000000);
#endif
}
static inline int64_t ae_sleep_ms_value(int64_t ms) {
    if (ms <= 0) return 0;
#ifdef _WIN32
    extern void __stdcall Sleep(unsigned long ms);
    Sleep((unsigned long)ms);
#else
    struct timespec ts;
    ts.tv_sec = (time_t)(ms / 1000);
    ts.tv_nsec = (long)((ms % 1000) * 1000000L);
    nanosleep(&ts, NULL);
#endif
    return ms;
}
static inline ae_status_result ae_try_create_dir_value(ae_str path) {
    if (path.len == 0) {
        return ae_status_fail_value(ae_str_alloc_copy("empty path", (int64_t)strlen("empty path")));
    }
    errno = 0;
    char *buffer = ae_str_alloc(path.len);
    memcpy(buffer, path.ptr, (size_t)path.len);
    buffer[path.len] = 0;
    ae_status_result out = ae_status_ok_value();
    for (int64_t at = 1; at <= path.len; at++) {
        if (at < path.len && !ae_is_separator(buffer[at])) continue;
        const char saved = buffer[at];
        buffer[at] = 0;
#ifdef _WIN32
        const bool skip = (at == 2 && buffer[1] == ':');
#else
        const bool skip = false;
#endif
        if (!skip) {
            if (!ae_path_is_dir_value(ae_str_from_parts(buffer, at, false))) {
                if (ae_path_mkdir(ae_str_from_parts(buffer, at, false)) != 0) {
                    if (errno != EEXIST) {
                        out = ae_status_fail_value(ae_io_error());
                        buffer[at] = saved;
                        break;
                    }
                }
            }
        }
        buffer[at] = saved;
    }
    free(buffer);
    return out;
}
static inline ae_status_result ae_try_set_cwd_value(ae_str path) {
    errno = 0;
    if (ae_path_chdir(path) != 0) return ae_status_fail_value(ae_io_error());
    return ae_status_ok_value();
}

// ---- Hash maps: string keys, i64-bit values --------------------------------
// Open addressing with linear probing. The value slot stores i64 bits, so the
// same table serves map[string, i64] and map[string, f64] (the emitter
// bit-casts the value); a parallel state array keeps slots packed. A deleted
// slot keeps probing alive until the next rehash.
typedef struct { ae_str key; int64_t value; } ae_map_slot;
typedef struct {
    ae_map_slot *slots;
    unsigned char *states;
    int64_t cap;
    int64_t len;
    int64_t used;
} ae_map;
#define AE_MAP_EMPTY 0
#define AE_MAP_FULL 1
#define AE_MAP_DELETED 2
#define AE_MAP_TAG(h) ((unsigned char)(0x80u | ((uint64_t)(h) >> 57)))
#define AE_MAP_IS_FULL(s) (((s) & 0x80u) != 0)
static inline ae_map ae_map_new(void) {
    ae_map m;
    m.slots = NULL;
    m.states = NULL;
    m.cap = 0;
    m.len = 0;
    m.used = 0;
    return m;
}
static inline uint64_t ae_map_hash(ae_str key) {
    uint64_t hash = UINT64_C(1469598103934665603);
    for (int64_t i = 0; i < key.len; i++) {
        hash ^= (uint64_t)(unsigned char)key.ptr[i];
        hash *= UINT64_C(1099511628211);
    }
    return hash;
}
static inline int64_t ae_map_slot_of(ae_str key, int64_t cap) {
    return (int64_t)(ae_map_hash(key) & (uint64_t)(cap - 1));
}
static inline int64_t ae_map_find(const ae_map *m, ae_str key) {
    if (m->cap == 0) return -1;
    const uint64_t h = ae_map_hash(key);
    const unsigned char tag = AE_MAP_TAG(h);
    const int64_t mask = m->cap - 1;
    int64_t at = (int64_t)(h & (uint64_t)mask);
    for (int64_t probes = 0; probes < m->cap; probes++) {
        const unsigned char state = m->states[at];
        if (state == AE_MAP_EMPTY) return -1;
        if (state == tag && ae_str_eq(m->slots[at].key, key)) return at;
        at = (at + 1) & mask;
    }
    return -1;
}
static void ae_map_grow(ae_map *m) {
    int64_t cap = m->cap == 0 ? 8 : m->cap;
    while ((m->len + 1) * 2 >= cap) {
        if (cap > INT64_MAX / 4) ae_trap("map too large");
        cap = cap * 2;
    }
    if (cap == m->cap && m->used == m->len) return;
    ae_map_slot *slots = (ae_map_slot *)malloc((size_t)cap * sizeof(ae_map_slot));
    unsigned char *states = (unsigned char *)malloc((size_t)cap);
    if (!slots || !states) ae_trap("out of memory");
    memset(states, AE_MAP_EMPTY, (size_t)cap);
    const int64_t mask = cap - 1;
    for (int64_t i = 0; i < m->cap; i++) {
        const unsigned char st = m->states[i];
        if (!AE_MAP_IS_FULL(st)) continue;
        int64_t at = (int64_t)(ae_map_hash(m->slots[i].key) & (uint64_t)mask);
        while (AE_MAP_IS_FULL(states[at])) at = (at + 1) & mask;
        slots[at] = m->slots[i];
        states[at] = st;
    }
    free(m->slots);
    free(m->states);
    m->slots = slots;
    m->states = states;
    m->cap = cap;
    m->used = m->len;
}
static inline void ae_map_put(ae_map *m, ae_str key, int64_t value) {
    if ((m->used + 1) * 2 >= m->cap) ae_map_grow(m);
    const uint64_t h = ae_map_hash(key);
    const unsigned char tag = AE_MAP_TAG(h);
    const int64_t mask = m->cap - 1;
    int64_t at = (int64_t)(h & (uint64_t)mask);
    int64_t reuse = -1;
    for (;;) {
        const unsigned char state = m->states[at];
        if (state == AE_MAP_EMPTY) break;
        if (state == AE_MAP_DELETED) {
            if (reuse < 0) reuse = at;
        } else if (state == tag && ae_str_eq(m->slots[at].key, key)) {
            m->slots[at].value = value;
            return;
        }
        at = (at + 1) & mask;
    }
    if (reuse >= 0) at = reuse;
    else m->used += 1;
    m->slots[at].key = ae_str_alloc_copy(key.ptr, key.len);
    m->slots[at].value = value;
    m->states[at] = tag;
    m->len += 1;
}
static inline int64_t ae_map_inc(ae_map *m, ae_str key, int64_t delta) {
    if ((m->used + 1) * 2 >= m->cap) ae_map_grow(m);
    const uint64_t h = ae_map_hash(key);
    const unsigned char tag = AE_MAP_TAG(h);
    const int64_t mask = m->cap - 1;
    int64_t at = (int64_t)(h & (uint64_t)mask);
    int64_t reuse = -1;
    for (;;) {
        const unsigned char state = m->states[at];
        if (state == AE_MAP_EMPTY) break;
        if (state == AE_MAP_DELETED) {
            if (reuse < 0) reuse = at;
        } else if (state == tag && ae_str_eq(m->slots[at].key, key)) {
            m->slots[at].value += delta;
            return m->slots[at].value;
        }
        at = (at + 1) & mask;
    }
    if (reuse >= 0) at = reuse;
    else m->used += 1;
    m->slots[at].key = ae_str_alloc_copy(key.ptr, key.len);
    m->slots[at].value = delta;
    m->states[at] = tag;
    m->len += 1;
    return delta;
}
static inline double ae_map_inc_f64(ae_map *m, ae_str key, double delta) {
    if ((m->used + 1) * 2 >= m->cap) ae_map_grow(m);
    const uint64_t h = ae_map_hash(key);
    const unsigned char tag = AE_MAP_TAG(h);
    const int64_t mask = m->cap - 1;
    int64_t at = (int64_t)(h & (uint64_t)mask);
    int64_t reuse = -1;
    for (;;) {
        const unsigned char state = m->states[at];
        if (state == AE_MAP_EMPTY) break;
        if (state == AE_MAP_DELETED) {
            if (reuse < 0) reuse = at;
        } else if (state == tag && ae_str_eq(m->slots[at].key, key)) {
            double current;
            memcpy(&current, &m->slots[at].value, sizeof current);
            current += delta;
            memcpy(&m->slots[at].value, &current, sizeof current);
            return current;
        }
        at = (at + 1) & mask;
    }
    if (reuse >= 0) at = reuse;
    else m->used += 1;
    m->slots[at].key = ae_str_alloc_copy(key.ptr, key.len);
    memcpy(&m->slots[at].value, &delta, sizeof delta);
    m->states[at] = tag;
    m->len += 1;
    return delta;
}
static inline bool ae_map_lookup(const ae_map *m, ae_str key, int64_t *out) {
    const int64_t at = ae_map_find(m, key);
    if (at < 0) return false;
    if (out) *out = m->slots[at].value;
    return true;
}
static inline bool ae_map_has(const ae_map *m, ae_str key) {
    return ae_map_find(m, key) >= 0;
}
static inline bool ae_map_remove(ae_map *m, ae_str key) {
    const int64_t at = ae_map_find(m, key);
    if (at < 0) return false;
    ae_str_release(&m->slots[at].key);
    m->slots[at].value = 0;
    m->states[at] = AE_MAP_DELETED;
    m->len -= 1;
    return true;
}
static inline int64_t ae_map_len(const ae_map *m) { return m->len; }
static inline int ae_map_cmp_key(const void *a, const void *b) {
    const ae_str x = *(const ae_str *)a;
    const ae_str y = *(const ae_str *)b;
    const int64_t common = x.len < y.len ? x.len : y.len;
    const int order = common > 0 ? memcmp(x.ptr, y.ptr, (size_t)common) : 0;
    if (order != 0) return order;
    return (x.len > y.len) - (x.len < y.len);
}
static inline ae_vec ae_map_keys(const ae_map *m) {
    ae_vec out = ae_vec_new((int64_t)sizeof(ae_str), ae_str_release_elem);
    for (int64_t i = 0; i < m->cap; i++) {
        if (!AE_MAP_IS_FULL(m->states[i])) continue;
        ae_str key = ae_str_alloc_copy(m->slots[i].key.ptr, m->slots[i].key.len);
        ae_vec_push(&out, &key);
    }
    // keys() is byte-order sorted, like the main runtime.
    if (out.len > 1) qsort(out.data, (size_t)out.len, sizeof(ae_str), ae_map_cmp_key);
    return out;
}
static inline void ae_map_release(ae_map *m) {
    for (int64_t i = 0; i < m->cap; i++) {
        if (AE_MAP_IS_FULL(m->states[i])) ae_str_release(&m->slots[i].key);
    }
    free(m->slots);
    free(m->states);
    m->slots = NULL;
    m->states = NULL;
    m->cap = 0;
    m->len = 0;
    m->used = 0;
}
static inline ae_map ae_map_take(ae_map *m) {
    ae_map out = *m;
    m->slots = NULL;
    m->states = NULL;
    m->cap = 0;
    m->len = 0;
    m->used = 0;
    return out;
}
static inline void ae_map_release_elem(void *p) { ae_map_release((ae_map *)p); }


// ---- String-valued hash maps -------------------------------------------------
// The same open-addressing table as the scalar map, with an owned ae_str in
// the value slot. A put copies both strings (the table owns fresh storage, so
// it never aliases program values); a get copies the value out for the
// ReadResult Ok payload; overwrites and removals release the old pair.
typedef struct { ae_str key; ae_str value; } ae_maps_slot;
typedef struct {
    ae_maps_slot *slots;
    unsigned char *states;
    int64_t cap;
    int64_t len;
    int64_t used;
} ae_maps;
static inline ae_maps ae_maps_new(void) {
    ae_maps m;
    m.slots = NULL;
    m.states = NULL;
    m.cap = 0;
    m.len = 0;
    m.used = 0;
    return m;
}
static inline int64_t ae_maps_find(const ae_maps *m, ae_str key) {
    if (m->cap == 0) return -1;
    const uint64_t h = ae_map_hash(key);
    const unsigned char tag = AE_MAP_TAG(h);
    const int64_t mask = m->cap - 1;
    int64_t at = (int64_t)(h & (uint64_t)mask);
    for (int64_t probes = 0; probes < m->cap; probes++) {
        const unsigned char state = m->states[at];
        if (state == AE_MAP_EMPTY) return -1;
        if (state == tag && ae_str_eq(m->slots[at].key, key)) return at;
        at = (at + 1) & mask;
    }
    return -1;
}
static void ae_maps_grow(ae_maps *m) {
    int64_t cap = m->cap == 0 ? 8 : m->cap;
    while ((m->len + 1) * 2 >= cap) {
        if (cap > INT64_MAX / 4) ae_trap("map too large");
        cap = cap * 2;
    }
    if (cap == m->cap && m->used == m->len) return;
    ae_maps_slot *slots = (ae_maps_slot *)malloc((size_t)cap * sizeof(ae_maps_slot));
    unsigned char *states = (unsigned char *)malloc((size_t)cap);
    if (!slots || !states) ae_trap("out of memory");
    memset(states, AE_MAP_EMPTY, (size_t)cap);
    const int64_t mask = cap - 1;
    for (int64_t i = 0; i < m->cap; i++) {
        const unsigned char st = m->states[i];
        if (!AE_MAP_IS_FULL(st)) continue;
        int64_t at = (int64_t)(ae_map_hash(m->slots[i].key) & (uint64_t)mask);
        while (AE_MAP_IS_FULL(states[at])) at = (at + 1) & mask;
        slots[at] = m->slots[i];
        states[at] = st;
    }
    free(m->slots);
    free(m->states);
    m->slots = slots;
    m->states = states;
    m->cap = cap;
    m->used = m->len;
}
static inline void ae_maps_put(ae_maps *m, ae_str key, ae_str value) {
    if ((m->used + 1) * 2 >= m->cap) ae_maps_grow(m);
    const uint64_t h = ae_map_hash(key);
    const unsigned char tag = AE_MAP_TAG(h);
    const int64_t mask = m->cap - 1;
    int64_t at = (int64_t)(h & (uint64_t)mask);
    int64_t reuse = -1;
    for (;;) {
        const unsigned char state = m->states[at];
        if (state == AE_MAP_EMPTY) break;
        if (state == AE_MAP_DELETED) {
            if (reuse < 0) reuse = at;
        } else if (state == tag && ae_str_eq(m->slots[at].key, key)) {
            ae_str fresh = ae_str_alloc_copy(value.ptr, value.len);
            ae_str_release(&m->slots[at].value);
            m->slots[at].value = fresh;
            return;
        }
        at = (at + 1) & mask;
    }
    if (reuse >= 0) at = reuse;
    else m->used += 1;
    m->slots[at].key = ae_str_alloc_copy(key.ptr, key.len);
    m->slots[at].value = ae_str_alloc_copy(value.ptr, value.len);
    m->states[at] = tag;
    m->len += 1;
}
static inline bool ae_maps_get_copy(const ae_maps *m, ae_str key, ae_str *out) {
    const int64_t at = ae_maps_find(m, key);
    if (at < 0) return false;
    *out = ae_str_alloc_copy(m->slots[at].value.ptr, m->slots[at].value.len);
    return true;
}
static inline bool ae_maps_has(const ae_maps *m, ae_str key) {
    return ae_maps_find(m, key) >= 0;
}
static inline bool ae_maps_remove(ae_maps *m, ae_str key) {
    const int64_t at = ae_maps_find(m, key);
    if (at < 0) return false;
    ae_str_release(&m->slots[at].key);
    ae_str_release(&m->slots[at].value);
    m->states[at] = AE_MAP_DELETED;
    m->len -= 1;
    return true;
}
static inline int64_t ae_maps_len(const ae_maps *m) { return m->len; }
static inline ae_vec ae_maps_keys(const ae_maps *m) {
    ae_vec out = ae_vec_new((int64_t)sizeof(ae_str), ae_str_release_elem);
    for (int64_t i = 0; i < m->cap; i++) {
        if (!AE_MAP_IS_FULL(m->states[i])) continue;
        ae_str key = ae_str_alloc_copy(m->slots[i].key.ptr, m->slots[i].key.len);
        ae_vec_push(&out, &key);
    }
    if (out.len > 1) qsort(out.data, (size_t)out.len, sizeof(ae_str), ae_map_cmp_key);
    return out;
}
static inline void ae_maps_release(ae_maps *m) {
    for (int64_t i = 0; i < m->cap; i++) {
        if (AE_MAP_IS_FULL(m->states[i])) {
            ae_str_release(&m->slots[i].key);
            ae_str_release(&m->slots[i].value);
        }
    }
    free(m->slots);
    free(m->states);
    m->slots = NULL;
    m->states = NULL;
    m->cap = 0;
    m->len = 0;
    m->used = 0;
}
static inline ae_maps ae_maps_take(ae_maps *m) {
    ae_maps out = *m;
    m->slots = NULL;
    m->states = NULL;
    m->cap = 0;
    m->len = 0;
    m->used = 0;
    return out;
}
static inline void ae_maps_release_elem(void *p) { ae_maps_release((ae_maps *)p); }


// ---- i64-keyed hash maps ----------------------------------------------------
// The same open-addressing table as the string-keyed families, with an int64
// key (map[i64, i64] and map[i64, string]). keys() sorts numerically, matching
// the interpreter's ordering.
typedef struct { int64_t key; int64_t value; } ae_imap_slot;
typedef struct {
    ae_imap_slot *slots;
    unsigned char *states;
    int64_t cap;
    int64_t len;
    int64_t used;
} ae_imap;
static inline ae_imap ae_imap_new(void) {
    ae_imap m;
    m.slots = NULL;
    m.states = NULL;
    m.cap = 0;
    m.len = 0;
    m.used = 0;
    return m;
}
static inline uint64_t ae_imap_hash(int64_t key) {
    uint64_t x = (uint64_t)key;
    x ^= x >> 33;
    x *= UINT64_C(0xff51afd7ed558ccd);
    x ^= x >> 33;
    x *= UINT64_C(0xc4ceb9fe1a85ec53);
    x ^= x >> 33;
    return x;
}
static inline int64_t ae_imap_slot_of(int64_t key, int64_t cap) {
    return (int64_t)(ae_imap_hash(key) & (uint64_t)(cap - 1));
}
static inline int64_t ae_imap_find(const ae_imap *m, int64_t key) {
    if (m->cap == 0) return -1;
    int64_t at = ae_imap_slot_of(key, m->cap);
    for (int64_t probes = 0; probes < m->cap; probes++) {
        const unsigned char state = m->states[at];
        if (state == AE_MAP_EMPTY) return -1;
        if (state == AE_MAP_FULL && m->slots[at].key == key) return at;
        at = (at + 1) & (m->cap - 1);
    }
    return -1;
}
static inline void ae_imap_grow(ae_imap *m) {
    int64_t cap = m->cap == 0 ? 8 : m->cap;
    while ((m->len + 1) * 2 >= cap) {
        if (cap > INT64_MAX / 4) ae_trap("map too large");
        cap = cap * 2;
    }
    if (cap == m->cap && m->used == m->len) return;
    ae_imap_slot *slots = (ae_imap_slot *)malloc((size_t)cap * sizeof(ae_imap_slot));
    unsigned char *states = (unsigned char *)malloc((size_t)cap);
    if (!slots || !states) ae_trap("out of memory");
    memset(states, AE_MAP_EMPTY, (size_t)cap);
    for (int64_t i = 0; i < m->cap; i++) {
        if (m->states[i] != AE_MAP_FULL) continue;
        int64_t at = ae_imap_slot_of(m->slots[i].key, cap);
        while (states[at] == AE_MAP_FULL) at = (at + 1) & (cap - 1);
        slots[at] = m->slots[i];
        states[at] = AE_MAP_FULL;
    }
    free(m->slots);
    free(m->states);
    m->slots = slots;
    m->states = states;
    m->cap = cap;
    m->used = m->len;
}
static inline void ae_imap_put(ae_imap *m, int64_t key, int64_t value) {
    ae_imap_grow(m);
    int64_t at = ae_imap_slot_of(key, m->cap);
    int64_t reuse = -1;
    for (;;) {
        const unsigned char state = m->states[at];
        if (state == AE_MAP_EMPTY) break;
        if (state == AE_MAP_DELETED) {
            if (reuse < 0) reuse = at;
        } else if (m->slots[at].key == key) {
            m->slots[at].value = value;
            return;
        }
        at = (at + 1) & (m->cap - 1);
    }
    if (reuse >= 0) at = reuse;
    else m->used += 1;
    m->slots[at].key = key;
    m->slots[at].value = value;
    m->states[at] = AE_MAP_FULL;
    m->len += 1;
}
static inline int64_t ae_imap_inc(ae_imap *m, int64_t key, int64_t delta) {
    ae_imap_grow(m);
    int64_t at = ae_imap_slot_of(key, m->cap);
    int64_t reuse = -1;
    for (;;) {
        const unsigned char state = m->states[at];
        if (state == AE_MAP_EMPTY) break;
        if (state == AE_MAP_DELETED) {
            if (reuse < 0) reuse = at;
        } else if (m->slots[at].key == key) {
            m->slots[at].value += delta;
            return m->slots[at].value;
        }
        at = (at + 1) & (m->cap - 1);
    }
    if (reuse >= 0) at = reuse;
    else m->used += 1;
    m->slots[at].key = key;
    m->slots[at].value = delta;
    m->states[at] = AE_MAP_FULL;
    m->len += 1;
    return delta;
}
static inline bool ae_imap_lookup(const ae_imap *m, int64_t key, int64_t *out) {
    const int64_t at = ae_imap_find(m, key);
    if (at < 0) return false;
    if (out) *out = m->slots[at].value;
    return true;
}
static inline bool ae_imap_has(const ae_imap *m, int64_t key) {
    return ae_imap_find(m, key) >= 0;
}
static inline bool ae_imap_remove(ae_imap *m, int64_t key) {
    const int64_t at = ae_imap_find(m, key);
    if (at < 0) return false;
    m->slots[at].value = 0;
    m->states[at] = AE_MAP_DELETED;
    m->len -= 1;
    return true;
}
static inline int64_t ae_imap_len(const ae_imap *m) { return m->len; }
static inline int ae_imap_cmp_key(const void *a, const void *b) {
    const int64_t x = *(const int64_t *)a;
    const int64_t y = *(const int64_t *)b;
    return (x > y) - (x < y);
}
static inline ae_vec ae_imap_keys(const ae_imap *m) {
    ae_vec out = ae_vec_new((int64_t)sizeof(int64_t), NULL);
    for (int64_t i = 0; i < m->cap; i++) {
        if (m->states[i] != AE_MAP_FULL) continue;
        ae_vec_push(&out, &m->slots[i].key);
    }
    if (out.len > 1) qsort(out.data, (size_t)out.len, sizeof(int64_t), ae_imap_cmp_key);
    return out;
}
static inline void ae_imap_release(ae_imap *m) {
    free(m->slots);
    free(m->states);
    m->slots = NULL;
    m->states = NULL;
    m->cap = 0;
    m->len = 0;
    m->used = 0;
}
static inline ae_imap ae_imap_take(ae_imap *m) {
    ae_imap out = *m;
    m->slots = NULL;
    m->states = NULL;
    m->cap = 0;
    m->len = 0;
    m->used = 0;
    return out;
}
static inline void ae_imap_release_elem(void *p) { ae_imap_release((ae_imap *)p); }


// ---- i64-keyed string-valued hash maps --------------------------------------
typedef struct { int64_t key; ae_str value; } ae_imaps_slot;
typedef struct {
    ae_imaps_slot *slots;
    unsigned char *states;
    int64_t cap;
    int64_t len;
    int64_t used;
} ae_imaps;
static inline ae_imaps ae_imaps_new(void) {
    ae_imaps m;
    m.slots = NULL;
    m.states = NULL;
    m.cap = 0;
    m.len = 0;
    m.used = 0;
    return m;
}
static inline int64_t ae_imaps_find(const ae_imaps *m, int64_t key) {
    if (m->cap == 0) return -1;
    int64_t at = ae_imap_slot_of(key, m->cap);
    for (int64_t probes = 0; probes < m->cap; probes++) {
        const unsigned char state = m->states[at];
        if (state == AE_MAP_EMPTY) return -1;
        if (state == AE_MAP_FULL && m->slots[at].key == key) return at;
        at = (at + 1) & (m->cap - 1);
    }
    return -1;
}
static inline void ae_imaps_grow(ae_imaps *m) {
    int64_t cap = m->cap == 0 ? 8 : m->cap;
    while ((m->len + 1) * 2 >= cap) {
        if (cap > INT64_MAX / 4) ae_trap("map too large");
        cap = cap * 2;
    }
    if (cap == m->cap && m->used == m->len) return;
    ae_imaps_slot *slots = (ae_imaps_slot *)malloc((size_t)cap * sizeof(ae_imaps_slot));
    unsigned char *states = (unsigned char *)malloc((size_t)cap);
    if (!slots || !states) ae_trap("out of memory");
    memset(states, AE_MAP_EMPTY, (size_t)cap);
    for (int64_t i = 0; i < m->cap; i++) {
        if (m->states[i] != AE_MAP_FULL) continue;
        int64_t at = ae_imap_slot_of(m->slots[i].key, cap);
        while (states[at] == AE_MAP_FULL) at = (at + 1) & (cap - 1);
        slots[at] = m->slots[i];
        states[at] = AE_MAP_FULL;
    }
    free(m->slots);
    free(m->states);
    m->slots = slots;
    m->states = states;
    m->cap = cap;
    m->used = m->len;
}
static inline void ae_imaps_put(ae_imaps *m, int64_t key, ae_str value) {
    ae_imaps_grow(m);
    int64_t at = ae_imap_slot_of(key, m->cap);
    int64_t reuse = -1;
    for (;;) {
        const unsigned char state = m->states[at];
        if (state == AE_MAP_EMPTY) break;
        if (state == AE_MAP_DELETED) {
            if (reuse < 0) reuse = at;
        } else if (m->slots[at].key == key) {
            ae_str fresh = ae_str_alloc_copy(value.ptr, value.len);
            ae_str_release(&m->slots[at].value);
            m->slots[at].value = fresh;
            return;
        }
        at = (at + 1) & (m->cap - 1);
    }
    if (reuse >= 0) at = reuse;
    else m->used += 1;
    m->slots[at].key = key;
    m->slots[at].value = ae_str_alloc_copy(value.ptr, value.len);
    m->states[at] = AE_MAP_FULL;
    m->len += 1;
}
static inline bool ae_imaps_get_copy(const ae_imaps *m, int64_t key, ae_str *out) {
    const int64_t at = ae_imaps_find(m, key);
    if (at < 0) return false;
    *out = ae_str_alloc_copy(m->slots[at].value.ptr, m->slots[at].value.len);
    return true;
}
static inline bool ae_imaps_has(const ae_imaps *m, int64_t key) {
    return ae_imaps_find(m, key) >= 0;
}
static inline bool ae_imaps_remove(ae_imaps *m, int64_t key) {
    const int64_t at = ae_imaps_find(m, key);
    if (at < 0) return false;
    ae_str_release(&m->slots[at].value);
    m->states[at] = AE_MAP_DELETED;
    m->len -= 1;
    return true;
}
static inline int64_t ae_imaps_len(const ae_imaps *m) { return m->len; }
static inline ae_vec ae_imaps_keys(const ae_imaps *m) {
    ae_vec out = ae_vec_new((int64_t)sizeof(int64_t), NULL);
    for (int64_t i = 0; i < m->cap; i++) {
        if (m->states[i] != AE_MAP_FULL) continue;
        ae_vec_push(&out, &m->slots[i].key);
    }
    if (out.len > 1) qsort(out.data, (size_t)out.len, sizeof(int64_t), ae_imap_cmp_key);
    return out;
}
static inline void ae_imaps_release(ae_imaps *m) {
    for (int64_t i = 0; i < m->cap; i++) {
        if (m->states[i] == AE_MAP_FULL) ae_str_release(&m->slots[i].value);
    }
    free(m->slots);
    free(m->states);
    m->slots = NULL;
    m->states = NULL;
    m->cap = 0;
    m->len = 0;
    m->used = 0;
}
static inline ae_imaps ae_imaps_take(ae_imaps *m) {
    ae_imaps out = *m;
    m->slots = NULL;
    m->states = NULL;
    m->cap = 0;
    m->len = 0;
    m->used = 0;
    return out;
}

// The i64-keyed f64 map is the i64-key table with IEEE-754 bits in the value
// slot; these wrappers are the names the pure backend's family dispatch uses.
typedef ae_imap ae_imapf;
static inline ae_imapf ae_imapf_new(void) { return ae_imap_new(); }
static inline void ae_imapf_put(ae_imapf *m, int64_t key, int64_t bits) { ae_imap_put(m, key, bits); }
static inline bool ae_imapf_lookup(const ae_imapf *m, int64_t key, int64_t *out) { return ae_imap_lookup(m, key, out); }
static inline double ae_imapf_inc_f64(ae_imapf *m, int64_t key, double delta) {
    int64_t bits = 0;
    double current = 0.0;
    if (ae_imap_lookup(m, key, &bits)) memcpy(&current, &bits, sizeof current);
    current += delta;
    memcpy(&bits, &current, sizeof bits);
    ae_imap_put(m, key, bits);
    return current;
}
static inline ae_vec ae_imapf_keys(const ae_imapf *m) { return ae_imap_keys(m); }
static inline ae_vec ae_imapf_values_f64(const ae_imapf *m) {
    ae_vec out = ae_vec_new((int64_t)sizeof(double), NULL);
    ae_vec keys = ae_imap_keys(m);
    for (int64_t i = 0; i < keys.len; i++) {
        int64_t bits = 0;
        double value = 0.0;
        const int64_t key = *(const int64_t *)ae_vec_at(&keys, i, 0, 0);
        if (ae_imap_lookup(m, key, &bits)) memcpy(&value, &bits, sizeof value);
        ae_vec_push(&out, &value);
    }
    ae_vec_release(&keys);
    return out;
}
static inline bool ae_imapf_has(const ae_imapf *m, int64_t key) { return ae_imap_has(m, key); }
static inline bool ae_imapf_remove(ae_imapf *m, int64_t key) { return ae_imap_remove(m, key); }
static inline int64_t ae_imapf_len(const ae_imapf *m) { return ae_imap_len(m); }
static inline void ae_imapf_release(ae_imapf *m) { ae_imap_release(m); }
static inline ae_imapf ae_imapf_take(ae_imapf *m) { return ae_imap_take(m); }
static inline void ae_imapf_release_elem(void *p) { ae_imapf_release((ae_imapf *)p); }
static inline void ae_imaps_release_elem(void *p) { ae_imaps_release((ae_imaps *)p); }

static inline ae_vec ae_imap_values(const ae_imap *m) {
    ae_vec out = ae_vec_new((int64_t)sizeof(int64_t), NULL);
    ae_vec keys = ae_imap_keys(m);
    for (int64_t i = 0; i < keys.len; i++) {
        int64_t value = 0;
        const int64_t key = *(const int64_t *)ae_vec_at(&keys, i, 0, 0);
        (void)ae_imap_lookup(m, key, &value);
        ae_vec_push(&out, &value);
    }
    ae_vec_release(&keys);
    return out;
}
static inline ae_vec ae_imaps_values(const ae_imaps *m) {
    ae_vec out = ae_vec_new((int64_t)sizeof(ae_str), ae_str_release_elem);
    ae_vec keys = ae_imaps_keys(m);
    for (int64_t i = 0; i < keys.len; i++) {
        ae_str value = {0};
        const int64_t key = *(const int64_t *)ae_vec_at(&keys, i, 0, 0);
        if (ae_imaps_get_copy(m, key, &value)) ae_vec_push(&out, &value);
    }
    ae_vec_release(&keys);
    return out;
}

// ---- Map values as vectors --------------------------------------------------
// values(m) walks the key set in byte order (matching keys()) and copies each
// value; a string value is an owned copy. The scalar map stores f64 values as
// bits, so the f64 accessor converts on the way out.
static inline ae_vec ae_map_values(const ae_map *m) {
    ae_vec out = ae_vec_new((int64_t)sizeof(int64_t), NULL);
    ae_vec keys = ae_map_keys(m);
    for (int64_t i = 0; i < keys.len; i++) {
        int64_t value = 0;
        const ae_str key = *(const ae_str *)ae_vec_at(&keys, i, 0, 0);
        (void)ae_map_lookup(m, key, &value);
        ae_vec_push(&out, &value);
    }
    ae_vec_release(&keys);
    return out;
}
static inline ae_vec ae_map_values_f64(const ae_map *m) {
    ae_vec out = ae_vec_new((int64_t)sizeof(double), NULL);
    ae_vec keys = ae_map_keys(m);
    for (int64_t i = 0; i < keys.len; i++) {
        int64_t bits = 0;
        double value = 0.0;
        const ae_str key = *(const ae_str *)ae_vec_at(&keys, i, 0, 0);
        if (ae_map_lookup(m, key, &bits)) memcpy(&value, &bits, sizeof value);
        ae_vec_push(&out, &value);
    }
    ae_vec_release(&keys);
    return out;
}
static inline ae_vec ae_maps_values(const ae_maps *m) {
    ae_vec out = ae_vec_new((int64_t)sizeof(ae_str), ae_str_release_elem);
    ae_vec keys = ae_maps_keys(m);
    for (int64_t i = 0; i < keys.len; i++) {
        ae_str value = {0};
        const ae_str key = *(const ae_str *)ae_vec_at(&keys, i, 0, 0);
        if (ae_maps_get_copy(m, key, &value)) ae_vec_push(&out, &value);
    }
    ae_vec_release(&keys);
    return out;
}
