PROFESSIONAL VFX, COMPOSITING AND MOTION GRAPHICS STUDIO
1. Mission
Extend the existing Rust + Slint video editing application with a comprehensive professional visual effects, compositing, animation, and motion graphics workspace.
The goal is to integrate the functionality associated with Adobe After Effects, Fusion, and professional compositing software directly into the existing video editor.
Do not create a separate application.
Do not rewrite or remove existing functionality.
Reuse the existing timeline engine, GPU infrastructure, multimedia backend, audio engine, project format, effect system, Manim integration, and export pipeline.
Create an original interface with familiar professional workflows rather than directly copying proprietary software interfaces.
Inspect the existing implementation before modifying anything. Identify reusable subsystems, architectural limitations, and necessary extensions.
Begin implementation immediately after establishing the implementation plan.
2. VFX and Motion Graphics workspace
Create a dedicated VFX Studio workspace.
Include:

* Composition viewer.
* Composition timeline.
* Layer hierarchy.
* Node-based compositor.
* Effects browser.
* Properties inspector.
* Animation graph editor.
* Motion tracking panel.
* Rotoscoping workspace.
* 3D scene viewer.
* Camera controls.
* Particle system editor.
* Expression editor.
* Asset browser.
* Render queue.
* Preview controls.
* Performance diagnostics.

Allow users to switch between layer-based and node-based compositing workflows.
Maintain the existing AMOLED black and purple visual identity.
Support customizable workspaces, resizable panels, fullscreen viewers, configurable shortcuts, and multiple monitors where supported.
3. Composition architecture
Implement a professional composition system.
Each composition must support:

* Independent resolution.
* Frame rate.
* Duration.
* Color space.
* Background settings.
* Pixel aspect ratio.
* Motion blur settings.
* Nested compositions.
* Transparent backgrounds.
* Render quality settings.
* Reusable composition assets.

Allow compositions to be embedded as clips in the existing video editing timeline.
Users must be able to:

* Create compositions directly from timeline clips.
* Group clips into compositions.
* Edit compositions independently.
* Nest compositions inside other compositions.
* Reuse compositions across sequences.
* Duplicate compositions.
* Create reusable motion graphics templates.
* Render compositions independently.
* Render compositions as part of the main sequence.

Changes to a composition must automatically propagate to every linked instance unless the user explicitly creates an independent copy.
Detect and prevent circular composition references.
Use rational timestamps and the existing frame-accurate timeline infrastructure.
4. Professional layer-based compositing
Implement a dedicated composition layer system.
Support:

* Video layers.
* Image layers.
* Audio layers.
* Text layers.
* Shape layers.
* Solid color layers.
* Adjustment layers.
* Null objects.
* Camera layers.
* Light layers.
* Particle layers.
* Procedural layers.
* Manim layers.
* Nested composition layers.
* 3D model layers where supported.

Each layer should support:

* Position.
* Scale.
* Rotation.
* Anchor point.
* Orientation.
* Opacity.
* Blend modes.
* Masks.
* Effects.
* Time remapping.
* Visibility.
* Parenting.
* Motion blur.
* 2D and 3D modes where appropriate.

Implement layer organization:

* Grouping.
* Renaming.
* Locking.
* Soloing.
* Color labels.
* Layer duplication.
* Layer ordering.
* Collapsible properties.
* Searchable properties.
* Selective property visibility.

Implement track mattes using alpha and luminance.
Support layer masks and effects without rasterizing source content unnecessarily.
5. Node-based compositing engine
Build a comprehensive directed acyclic graph-based compositing engine.
Provide nodes for:
Input and output

* Media input.
* Image sequence input.
* Composition input.
* Manim scene input.
* Solid color.
* Transparent background.
* Final output.

Image processing

* Transform.
* Crop.
* Resize.
* Merge.
* Blend.
* Color correction.
* Color-space conversion.
* Blur.
* Sharpen.
* Glow.
* Film grain.
* Noise.
* Distortion.
* Chroma key.
* Luma key.
* Mask.
* Alpha operations.
* Channel operations.
* LUT processing.
* Displacement.
* Motion blur.
* Optical flow.

Advanced processing

* Motion tracking.
* Camera tracking data.
* Rotoscoping masks.
* Particle generation.
* Procedural textures.
* Depth maps.
* Normal maps.
* 3D scene rendering.
* Custom shader processing.

Create a performant graphical node editor supporting:

* Typed input and output ports.
* Node connections.
* Drag-and-drop creation.
* Searchable node catalog.
* Node groups.
* Node commenting.
* Rerouting connections.
* Automatic layout.
* Zooming and panning.
* Multi-node selection.
* Copy and paste.
* Reusable node templates.
* Node preview thumbnails.
* Node disabling.
* Intermediate output inspection.
* Error highlighting.

Prevent incompatible connections and graph cycles.
Implement dependency tracking, dirty propagation, intermediate caching, and demand-driven evaluation.
Only evaluate nodes required for the currently requested output.
The layer-based compositor and node-based compositor should share the same underlying processing infrastructure wherever practical.
Do not create two unrelated render engines.
6. Advanced animation system
Extend the existing keyframe system into a professional animation engine.
Support:

* Linear interpolation.
* Hold interpolation.
* Cubic Bezier interpolation.
* Ease in.
* Ease out.
* Ease in/out.
* Spring animation.
* Bounce animation.
* Elastic animation.
* Custom interpolation curves.
* Spatial interpolation.
* Temporal interpolation.
* Quaternion interpolation for 3D rotation.

Implement a comprehensive animation graph editor with:

* Value graphs.
* Velocity graphs.
* Editable Bezier handles.
* Multiple animated channels.
* Channel isolation.
* Curve normalization.
* Keyframe snapping.
* Keyframe scaling.
* Keyframe copying.
* Keyframe reversal.
* Animation presets.
* Motion path editing.
* Tangent editing.

Support animatable properties throughout the application.
Preview and export must evaluate animation consistently.
7. Expression and procedural animation engine
Implement a safe, documented expression system for controlling animated properties programmatically.
Support expressions referencing:

* Composition time.
* Frame number.
* Layer properties.
* Other animation channels.
* Parent transforms.
* Mathematical functions.
* Random values.
* Seeded noise.
* Audio amplitude.
* Audio frequency data.
* User-defined parameters.

Provide built-in expression functions for:

* Wiggle-style procedural movement.
* Looping animations.
* Oscillation.
* Spring motion.
* Bounce.
* Smooth damping.
* Interpolation.
* Remapping.
* Clamping.
* Noise.
* Deterministic randomization.

Investigate a restricted expression language or suitable sandboxed scripting engine.
Do not grant expressions unrestricted filesystem, process, network, or operating-system access.
Detect cyclic property dependencies.
Support execution limits and cancellation.
Ensure expressions are deterministic during offline rendering unless explicitly configured otherwise.
Create an expression editor with:

* Syntax highlighting.
* Error reporting.
* Autocompletion where feasible.
* Function documentation.
* Expression presets.
* Live value previews.

Support optional Python automation through separately isolated, explicitly trusted worker processes.
8. Layer parenting and rigging
Implement hierarchical transformation systems.
Support:

* Parent-child relationships.
* Null objects.
* Transformation inheritance.
* Selective inheritance.
* Position constraints.
* Rotation constraints.
* Scale constraints.
* Look-at constraints.
* Path constraints.
* Distance constraints.
* Forward kinematics.
* Inverse kinematics for suitable rigs.
* Bone chains.
* Control handles.
* Controller layers.

Provide visual parenting tools.
Prevent cyclic parent relationships.
Allow complex motion graphics and character animations to be organized into reusable rigs.
9. Professional motion tracking
Implement a real motion tracking subsystem.
Investigate suitable maintained computer vision backends, including OpenCV where appropriate.
Support:

* Single-point tracking.
* Two-point tracking.
* Multi-point tracking.
* Translation tracking.
* Rotation tracking.
* Scale tracking.
* Perspective tracking.
* Planar tracking.
* Feature tracking.
* Object tracking.
* Forward tracking.
* Backward tracking.
* Bidirectional tracking.

Provide:

* Tracking regions.
* Search regions.
* Confidence indicators.
* Lost-track detection.
* Manual correction.
* Track smoothing.
* Track visualization.
* Track export.
* Track-to-layer attachment.

Enable tracked data to drive:

* Text.
* Shapes.
* Masks.
* Blur regions.
* Replacement screens.
* Motion graphics.
* Particle emitters.
* Manim compositions.

Implement perspective corner pinning for screen replacement and planar compositing.
Tracking must perform actual image analysis.
Do not generate fabricated tracking paths.
10. Camera tracking and stabilization
Implement or progressively develop:

* Feature-based camera motion estimation.
* Camera motion solving.
* Camera calibration where applicable.
* Camera movement reconstruction.
* 3D scene tracking.
* Camera-relative object placement.
* Horizon stabilization.
* Translation stabilization.
* Rotation stabilization.
* Perspective stabilization.

Provide stabilization modes with:

* Adjustable smoothing.
* Automatic cropping.
* Manual cropping.
* Edge handling.
* Motion limits.
* Before-and-after comparison.

Distinguish true 3D camera solving from ordinary 2D motion tracking.
Display tracking confidence and limitations.
Do not claim successful camera reconstruction when insufficient scene information is available.
11. Rotoscoping and advanced masking
Create a dedicated rotoscoping workspace.
Support:

* Bezier masks.
* Polygon masks.
* Freehand masks.
* Elliptical masks.
* Mask path animation.
* Feathering.
* Variable feathering.
* Mask expansion.
* Mask contraction.
* Mask inversion.
* Mask opacity.
* Mask combination.
* Mask subtraction.
* Per-vertex animation.
* Motion-tracked masks.
* Multiple masks per layer.

Implement optional AI-assisted rotoscoping through appropriately licensed local segmentation and video object tracking models.
Provide:

* Automatic subject selection.
* Object selection.
* Background segmentation.
* Foreground refinement.
* Temporal mask propagation.
* Manual correction frames.
* Mask consistency controls.
* Edge refinement.
* Hair and fur refinement where feasible.
* Mask confidence visualization.

Use optional local inference backends.
Never automatically download large AI models without user approval.
Keep ordinary masking and manual rotoscoping fully functional without AI.
Preserve manual corrections during subsequent mask propagation.
12. Professional keying and compositing
Implement:

* Green-screen keying.
* Blue-screen keying.
* Chroma keying.
* Luminance keying.
* Difference keying where appropriate.
* Color range keying.
* Garbage mattes.
* Holdout mattes.
* Despill.
* Edge cleanup.
* Edge color correction.
* Matte erosion.
* Matte dilation.
* Matte feathering.
* Light wrapping.
* Background replacement.
* Foreground color matching.
* Alpha channel inspection.

Support high-precision alpha processing.
Correctly distinguish straight and premultiplied alpha.
Perform compositing in appropriate color spaces, including linear-light workflows where required.
Provide professional preview modes for:

* Final composite.
* Alpha channel.
* Foreground.
* Background.
* Matte.
* Individual color channels.

13. 3D compositing environment
Extend the compositor with a genuine 3D scene environment.
Use WGPU and WGSL or compatible native rendering infrastructure.
Support:

* 3D-positioned 2D layers.
* 3D text where implemented.
* Extruded shapes.
* 3D scene transforms.
* Perspective cameras.
* Orthographic cameras.
* Camera animation.
* Camera depth of field.
* Camera clipping planes.
* Camera focal length.
* Camera field of view.
* Point lights.
* Directional lights.
* Spotlights.
* Ambient lighting.
* Shadows.
* Materials.
* Texture mapping.
* Image-based lighting where practical.

Investigate importing:

* glTF.
* GLB.
* OBJ.
* Other documented and reliably supported 3D formats.

Implement physically based rendering where appropriate.
Support rendering 3D scenes into 2D compositions with transparent outputs.
Provide a native 3D viewport with:

* Orbit.
* Pan.
* Zoom.
* Perspective view.
* Front view.
* Side view.
* Top view.
* Transform gizmos.
* Object picking.
* Coordinate axes.
* Scene hierarchy.

Do not attempt to recreate a full general-purpose 3D modeling application.
Prioritize 3D motion graphics and compositing functionality.
14. Particle simulation engine
Implement a professional GPU-accelerated particle system.
Support:

* Point emitters.
* Line emitters.
* Box emitters.
* Sphere emitters.
* Image-based emitters.
* Text-based emitters.
* Mask-based emitters.
* Layer-based emitters.

Particle parameters:

* Emission rate.
* Lifetime.
* Initial velocity.
* Acceleration.
* Gravity.
* Drag.
* Turbulence.
* Wind.
* Rotation.
* Scale.
* Opacity.
* Color over lifetime.
* Size over lifetime.
* Velocity over lifetime.
* Randomization.
* Seed.
* Collision where feasible.

Support particle appearances including:

* Sprites.
* Images.
* Shapes.
* Streaks.
* Trails.
* Billboards.
* Instanced geometry where supported.

Provide original presets for:

* Rain.
* Snow.
* Dust.
* Sparks.
* Smoke-like particles.
* Embers.
* Confetti.
* Stars.
* Floating particles.
* Energy effects.
* Abstract motion graphics.

Distinguish visually approximated particle effects from genuine fluid simulation.
Implement deterministic simulation seeds, fixed timesteps, caching, and checkpointing to support reproducible offline rendering and timeline seeking.
Use GPU compute workloads where appropriate.
15. Procedural graphics and noise
Create procedural generation tools.
Support:

* Perlin-style noise.
* Simplex-style noise.
* Cellular noise.
* Fractal noise.
* Turbulence.
* Procedural gradients.
* Geometric patterns.
* Checkerboard patterns.
* Animated grids.
* Wave functions.
* Voronoi-style patterns.
* Displacement fields.
* Procedural textures.
* Animated masks.
* Audio-reactive graphics.

Allow procedural graphics to be:

* Animated.
* Masked.
* Combined.
* Used as displacement maps.
* Used as particle emitters.
* Applied as layer effects.
* Exported independently.

Expose editable parameters and deterministic seeds.
16. Advanced motion graphics tools
Implement:

* Parametric shapes.
* Bezier paths.
* Shape repeaters.
* Path trimming.
* Path offsets.
* Shape merging.
* Animated strokes.
* Gradient animation.
* Stroke reveal.
* Shape morphing.
* Path animation.
* Text animation.
* Per-character animation.
* Per-word animation.
* Text-on-path animation.
* Kinetic typography.
* Counters.
* Animated numbers.
* Animated charts.
* Lower thirds.
* Title sequences.
* Logo animation.

Create reusable motion graphics templates with user-exposed controls.
Template authors must be able to expose:

* Text.
* Colors.
* Images.
* Fonts.
* Numeric parameters.
* Checkboxes.
* Animation duration.
* Layout options.
* Effect parameters.

Allow templates to be used directly inside the main video editing timeline.
17. Puppet deformation and character animation
Implement a mesh-based deformation system.
Support:

* Automatic or manually generated deformation meshes.
* Puppet pins.
* Position pins.
* Rotation pins.
* Mesh deformation.
* Influence weighting.
* Bone-based deformation.
* Character rigs.
* Inverse kinematics.
* Mesh resolution controls.
* Animation of deformation points.

Provide visual manipulation tools.
Investigate optional audio-driven lip synchronization and facial animation through local processing.
Preserve editable deformation data.
Avoid baking animations into raster frames unless explicitly requested or required for export.
18. Advanced temporal effects
Implement:

* Frame blending.
* Motion-compensated frame interpolation.
* Optical flow.
* Slow motion.
* Time stretching.
* Time remapping.
* Reverse motion.
* Freeze frames.
* Echo.
* Motion trails.
* Time displacement.
* Temporal noise reduction.
* Temporal averaging.
* Frame accumulation.
* Directional motion blur.

Implement motion blur using temporal sampling and/or reliable motion-vector techniques.
Support configurable:

* Shutter angle.
* Shutter offset.
* Sample count.
* Preview quality.
* Final rendering quality.

Use correct frame timing and handle variable-frame-rate media.
Prevent temporal effects from requesting unbounded frame histories.
Provide caching, bounded memory usage, and cancellation.
19. Advanced visual effects library
Expand the existing effect system with professional VFX effects.
Include:

* Lens flare.
* Advanced glow.
* Bloom.
* Light rays.
* Volumetric-style lighting approximations.
* Heat distortion.
* Turbulent displacement.
* Lens distortion.
* Liquify.
* Warp.
* Mesh warp.
* Wave distortion.
* Ripple distortion.
* Kaleidoscope.
* Fractal patterns.
* Chromatic aberration.
* Film damage.
* Datamosh-style visual effects.
* VHS-style effects.
* CRT simulation.
* Digital glitch.
* Pixel sorting.
* Halftone.
* Posterization.
* Advanced depth blur.
* Bokeh.
* Lens blur.
* Depth-based compositing where depth data exists.

Each effect must expose meaningful configurable parameters.
Support keyframes, masks, presets, GPU processing, and CPU fallback where practical.
Create original effect algorithms and assets.
Do not copy proprietary plugins or shaders.
20. Custom shader development workspace
Create an optional shader development environment.
Support:

* WGSL code editing.
* Syntax highlighting.
* Shader compilation.
* Compilation errors.
* Live preview.
* Uniform parameters.
* Texture inputs.
* Time inputs.
* Resolution inputs.
* Mouse inputs where applicable.
* User-exposed parameters.
* Shader presets.
* Reusable shader packages.

Allow custom shaders to function as:

* Video effects.
* Generators.
* Transitions.
* Compositing nodes.
* Procedural graphics.
* Post-processing effects.

Validate shaders before execution.
Use resource limits and appropriate GPU safety controls.
Handle compilation failures and GPU device loss gracefully.
Never allow a faulty custom shader to silently destroy a project.
21. Audio-reactive motion graphics
Integrate the existing audio engine with animation systems.
Support:

* Audio amplitude analysis.
* Peak detection.
* RMS analysis.
* FFT frequency analysis.
* Frequency bands.
* Beat detection where reliable.
* Audio envelopes.
* Audio-triggered animation.
* Audio spectrum visualization.
* Waveform graphics.

Allow audio analysis data to drive:

* Position.
* Scale.
* Rotation.
* Opacity.
* Colors.
* Particle emission.
* Shader parameters.
* Text animation.
* Manim animation parameters.

Provide smoothing and sensitivity controls.
Cache analyzed audio data.
Ensure audio-reactive effects remain synchronized during preview and export.
22. Manim integration
Deepen the existing Manim Studio integration.
Support rendering Manim scenes as:

* Composition layers.
* Node inputs.
* Transparent overlays.
* Animated textures.
* Motion graphics templates.
* Timeline clips.

Allow users to expose Python scene parameters as editable composition properties.
Support:

* Dynamic scene parameters.
* Mathematical animations.
* Data visualizations.
* Audio-reactive input data.
* External CSV and JSON data.
* Configurable render quality.
* Alpha-preserving rendering where supported.
* Render caching.
* Background rendering.
* Render cancellation.

Maintain compatibility with the isolated Python worker infrastructure.
Keep the last successful render when a subsequent render fails.
Never automatically execute scripts imported from untrusted projects.
23. VFX plugin architecture
Extend the existing plugin system to support:

* Custom visual effects.
* Compositing nodes.
* Particle generators.
* Tracking algorithms.
* Masking algorithms.
* Shader packages.
* Motion graphics templates.
* Expression functions.
* 3D render components.

Investigate compatibility with documented OpenFX interfaces where practical and legally appropriate.
Do not promise compatibility with proprietary After Effects plugins.
Use versioned extension interfaces.
Provide example plugins and development documentation.
24. Performance and rendering architecture
VFX functionality must not compromise ordinary video editing performance.
Implement:

* Demand-driven graph evaluation.
* Dirty-node invalidation.
* GPU texture pooling.
* Intermediate render caching.
* Tile-based processing where appropriate.
* Proxy-resolution compositing.
* Adaptive preview quality.
* Frame prefetching.
* Background rendering.
* Bounded memory usage.
* VRAM budgeting.
* Cache eviction.
* Disk-backed frame caches.
* Cancellation of obsolete requests.
* Shader pipeline caching.
* Simulation checkpoints.

Avoid unnecessary GPU readbacks and repeated texture uploads.
Make render operations asynchronous.
Target responsive editing on suitable modern NVIDIA, AMD, Intel, and Apple GPUs.
Provide CPU fallback where feasible.
Preview and final export must use the same authoritative composition definitions, color handling, effects, animation logic, and timing.
Do not render incorrect results merely to maintain preview performance.
Clearly distinguish draft previews from final-quality output.
25. Export and interoperability
Extend the existing export infrastructure.
Support:

* Individual composition exports.
* Entire sequence exports.
* Transparent video.
* PNG image sequences.
* OpenEXR sequences where supported.
* Alpha-preserving intermediate codecs.
* High-bit-depth exports.
* Motion graphics template exports.
* Scene and animation data exports where appropriate.

Investigate documented interchange formats for:

* Animation curves.
* Camera data.
* Tracking data.
* 3D scenes.
* Motion graphics assets.
* Vector paths.
* OpenTimelineIO-compatible timeline information.

Do not claim complete compatibility with proprietary After Effects project files.
Warn users when external formats cannot preserve editable composition information.
26. Project format and recovery
Extend the existing native project format to store:

* Compositions.
* Layer hierarchies.
* Node graphs.
* Node parameters.
* Tracking data.
* Rotoscoping data.
* Expression source.
* Animation curves.
* Particle systems.
* 3D scenes.
* Camera data.
* Lighting.
* Rigging.
* Manim references.
* Motion graphics templates.

Implement project schema migrations.
Ensure older video projects remain readable.
Preserve undo and redo across VFX operations.
Maintain autosave and crash recovery.
Do not embed enormous generated caches into ordinary project files.
27. Testing requirements
Add meaningful automated tests for:

* Graph validation.
* Cycle detection.
* Node evaluation.
* Cache invalidation.
* Layer compositing.
* Layer parenting.
* Animation interpolation.
* Expression evaluation.
* Deterministic rendering.
* Particle simulation.
* Alpha handling.
* Mask rendering.
* Motion tracking using synthetic footage.
* Camera transforms.
* 3D rendering.
* Temporal sampling.
* Audio synchronization.
* Manim integration.
* Composition serialization.
* Project migration.
* Preview and export consistency.
* GPU and CPU rendering consistency where applicable.

Create integration tests that produce real rendered output.
Include visual regression tests using original synthetic fixtures.
Verify that users can create a composition, animate layers, connect processing nodes, apply tracking data, render effects, insert the composition into a video sequence, save the project, reopen it, and export the final video.
Never claim tests have passed unless they were actually executed successfully.
28. Implementation phases
Phase 1:

* Audit existing architecture.
* Composition data model.
* Composition timeline.
* Layer hierarchy.
* Basic composition rendering.

Phase 2:

* Node graph engine.
* GPU node processing.
* Advanced keyframes.
* Graph editor.
* Parenting.

Phase 3:

* Expressions.
* Procedural graphics.
* Motion graphics templates.
* Custom shaders.

Phase 4:

* Motion tracking.
* Stabilization.
* Advanced masking.
* Rotoscoping.
* Keying.

Phase 5:

* 3D compositing.
* Cameras.
* Lights.
* Particle simulation.

Phase 6:

* Rigging.
* Deformation.
* Advanced temporal effects.
* Audio-reactive effects.
* Additional Manim integration.

Phase 7:

* Plugin interfaces.
* Export interoperability.
* Optimization.
* Testing.
* Documentation.
* Production readiness.

Maintain a functional build between phases.
Prioritize genuine functional vertical slices over implementing hundreds of superficial controls.
29. Strict requirements

* Do not rewrite the existing video editor.
* Do not introduce a separate executable.
* Keep Slint as the primary GUI.
* Keep Rust as the primary implementation language.
* Reuse existing GPU infrastructure.
* Reuse existing FFmpeg integration.
* Preserve existing projects.
* Do not fabricate tracking results.
* Do not fabricate AI functionality.
* Do not fabricate GPU acceleration.
* Do not create cosmetic-only node systems.
* Do not implement placeholder particle simulations.
* Do not freeze the editor during background processing.
* Do not execute untrusted scripts automatically.
* Do not introduce mandatory accounts or subscriptions.
* Do not copy proprietary application interfaces or assets.
* Do not claim unsupported plugin compatibility.

Update architecture documentation, development status, roadmap, supported features, and testing documentation.
Investigate actual dependency APIs and compatibility before implementation.
Implement, build, run, test, profile, diagnose, fix, and verify continuously.
The goal is a single professional native video application combining non-linear editing, visual effects, node-based compositing, motion graphics, 3D compositing, programmable Manim animation, and comprehensive multimedia exporting.
Begin implementation immediately.
