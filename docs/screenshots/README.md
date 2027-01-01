# Screenshot maintenance

The main README shows the whole tool registry, not only the layout editor.
Keep that gallery current when tools are added or their interface changes.

Capture actual GTK windows in an isolated desktop with disposable sample data.
Use readable, consistent window sizes; crop only to the application window.
Populate previews and results where possible rather than showing empty forms.
Do not include personal files, credentials, live machine names, or real pairing
material. Show hardware-dependent features as unavailable where the desktop
does not advertise them; do not simulate capabilities in screenshots.

- PowerRename, disk usage, cleanup and File Locksmith use disposable test files
  and a deliberately held sample file lock.
- Screenshot studio, ZoomIt and Text extractor use the same synthetic release
  checklist; the app performs the redaction, annotation and OCR.
- USB over IP shows an actual isolated virtual serial peripheral shared and attached using the native kernel drivers; additional catalog and port views are in [its guide](../usb-over-ip.md).
- Mouse without Borders shows a sample pairing setup, not a granted session.
- Existing multi-monitor layout variations remain in [Desk layouts](../desk-layouts.md#layout-examples).

Every screenshot in the gallery links to its full-resolution PNG. Verify image
integrity and the README links before publishing.
