# Security

Report vulnerabilities privately through GitHub security advisories on this repository.

Current scope: the app opens local `.yvproj` JSON files (parsed with serde; unknown or newer formats are
rejected). It executes no scripts and loads no plugins yet. When Manim and plugin support land, untrusted
scripts will never run automatically and process isolation will not be described as a sandbox unless
real OS-level isolation exists.
