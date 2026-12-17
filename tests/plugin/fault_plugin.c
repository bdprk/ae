#include <string.h>
#include <unistd.h>

const char *ae_fault(const char *input) {
    if (!input) return "ok";
    if (strcmp(input, "hang") == 0) {
        sleep(10);
        return "late";
    }
    if (strcmp(input, "crash") == 0) {
        volatile char *invalid = 0;
        *invalid = 1;
    }
    return "ok";
}
