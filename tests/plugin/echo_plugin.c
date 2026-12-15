#include <stdio.h>
#include <string.h>

const char *ae_echo(const char *input) {
    static char output[1024];
    snprintf(output, sizeof output, "echo:%s", input ? input : "");
    return output;
}
