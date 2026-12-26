from manim import *

START = 0  # param: From
END = 10000  # param: To
LABEL = "subscribers"  # param: Label
COLOR = "#8B5CF6"  # param: Highlight


class Counter(Scene):
    def construct(self):
        value = ValueTracker(START)
        number = always_redraw(lambda: Text(f"{value.get_value():,.0f}", weight=BOLD).scale(2))
        label = Text(LABEL, color=GRAY_B).scale(0.6).shift(DOWN * 1.2)
        self.add(number, label)
        self.play(value.animate.set_value(END), run_time=3, rate_func=smooth)
        self.play(Indicate(number, color=COLOR))
        self.wait(1)
