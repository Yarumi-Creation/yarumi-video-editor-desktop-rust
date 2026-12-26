import json

from manim import *

# Yarumi writes the measured sound of the sequence to a file, one value from 0 to 1 per frame:
# loudness, bass, mids, treble and beat, and "fps".
SOUND = ""  # param sound: Sound
SECONDS = 5.0  # param: Seconds
COLOR = "#8B5CF6"  # param: Color


class SoundRings(Scene):
    def construct(self):
        with open(SOUND, encoding="utf-8") as f:
            sound = json.load(f)
        time = ValueTracker(0)

        def level(name):
            values = sound[name]
            at = int(time.get_value() * sound["fps"])
            return values[at] if at < len(values) else 0

        def ring(name, size, reach):
            return always_redraw(
                lambda: Circle(radius=size + reach * level(name), color=COLOR, stroke_width=4 + 10 * level(name))
            )

        self.add(ring("bass", 1.0, 1.0), ring("mids", 2.0, 0.8), ring("treble", 2.9, 0.6))
        self.play(time.animate.set_value(SECONDS), run_time=SECONDS, rate_func=linear)
