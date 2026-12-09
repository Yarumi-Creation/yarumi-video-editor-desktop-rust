from manim import *


class Counter(Scene):
    def construct(self):
        value = ValueTracker(0)
        number = always_redraw(lambda: Text(f"{value.get_value():,.0f}", weight=BOLD).scale(2))
        label = Text("subscribers", color=GRAY_B).scale(0.6).shift(DOWN * 1.2)
        self.add(number, label)
        self.play(value.animate.set_value(10000), run_time=3, rate_func=smooth)
        self.play(Indicate(number, color=PURPLE))
        self.wait(1)
