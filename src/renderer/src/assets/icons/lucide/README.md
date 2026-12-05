# Lucide UI icons

These SVG files are unmodified icons downloaded from the official
[`lucide-icons/lucide`](https://github.com/lucide-icons/lucide) repository on
2026-08-04, with menu and Settings navigation additions fetched from the same
source on 2026-08-30 and canvas material additions on 2026-09-28, and the canvas
Tools menu additions (`wrench`, `undo-2`) on 2026-10-12.
Refresh/reset additions (`rotate-cw`, `rotate-ccw`) were fetched from the same
official source on 2026-10-26. The `star` icon was fetched from the official source
on 2026-12-02, and `git-compare` for text material changes on 2026-12-05.
They are vendored as local assets so CanvasTTY does not need to
execute or fetch an icon package from npm.

The files are used as CSS masks, which lets interface actions inherit the
surrounding text color without modifying the SVG geometry. Brand/provider
marks live separately under `assets/providers` and are never recolored.

Lucide is licensed under the ISC License.
