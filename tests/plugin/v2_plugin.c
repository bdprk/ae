#include <stdio.h>
#include <string.h>

int ae_plugin_abi_version(void) {
    return 2;
}

const char *ae_plugin_manifest(void) {
    return "{\"abi\":2,\"name\":\"v2-demo\",\"capabilities\":[\"echo\",\"fail\"]}";
}

int ae_plugin_call_v2(const char *symbol, const char *input, const char **output) {
    if (!symbol || !output) return 2;
    if (strcmp(symbol, "echo") == 0) {
        static char buffer[512];
        snprintf(buffer, sizeof buffer, "echo:%s", input ? input : "");
        *output = buffer;
        return 0;
    }
    if (strcmp(symbol, "fail") == 0) {
        *output = "plugin error detail";
        return 7;
    }
    *output = "no such symbol";
    return 4;
}
