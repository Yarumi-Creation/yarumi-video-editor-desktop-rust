# Roadmap

1. **Foundation** — workspace, time model, Slint shell, themes, CI. *(done, see status)*
2. **Editing engine** — FFmpeg probe/decode in a `media` crate with async decode threads and frame cache,
   media bin import, CPAL audio with audio-master clock, waveform/thumbnail caches, autosave, basic export.
3. **GPU** — WGPU compositor rendering into a texture shared with Slint (`unstable-wgpu-30`), WGSL
   blending/scaling/colour conversion, hardware decode/encode detection (NVDEC/NVENC, AMF, QSV, VAAPI,
   VideoToolbox, D3D11VA) with honest capability reporting.
4. **Pro editing** — keyframes + graph editor, transitions, effects stack, colour workspace + scopes,
   audio mixer, titles, proxies, rate stretch / time remap.
5. **Manim Studio** — isolated Python environment manager, worker process with IPC, code editor,
   templates, render cache, timeline clips linked to scripts, trust prompts.
6. **File converter** — capability registry, media/image/archive conversion queue.
7. **Advanced** — subtitles, local transcription, multicam, plugins, OTIO/EDL interchange.
8. **VFX Studio** — compositions, layers, curves, nodes, formulas, shaders, 2D tracking, 3D layers and particles
   *(done)*, then rigging, time effects and more; see
   [docs/VFX_PLAN.md](docs/VFX_PLAN.md).
9. **Release** — packaging (MSI/zip, AppImage/deb/rpm, dmg), benchmarks, accessibility and security review.
