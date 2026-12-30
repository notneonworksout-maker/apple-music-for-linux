/* Native runtime capability preflight, not playback. No remote page or media. */
#include <gtk/gtk.h>
#include <webkit/webkit.h>
#include <stdio.h>

int main(void) {
    printf("WebKitGTK runtime: %u.%u.%u\n", webkit_get_major_version(),
        webkit_get_minor_version(), webkit_get_micro_version());
    printf("GTK runtime: %u.%u.%u\n", gtk_get_major_version(),
        gtk_get_minor_version(), gtk_get_micro_version());
    if (!gtk_init_check()) {
        puts("SKIP: no usable display. Cannot establish WebView/EME runtime compatibility.");
        return 77;
    }
    WebKitSettings *settings = webkit_settings_new();
    if (!settings) return 1;
    webkit_settings_set_enable_encrypted_media(settings, TRUE);
    printf("Encrypted media property: %s (property alone is not CDM or Apple Music proof)\n",
        webkit_settings_get_enable_encrypted_media(settings) ? "enabled" : "disabled");
    g_object_unref(settings);
    puts("No media, license, account, or service requests made.");
    return 0;
}
