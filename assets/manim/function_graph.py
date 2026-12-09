from manim import *


class FunctionGraph(Scene):
    def construct(self):
        axes = Axes(x_range=[0, 10, 1], y_range=[-1.5, 1.5, 0.5], x_length=10, y_length=4)
        curve = axes.plot(lambda x: np.sin(x), color=PURPLE)
        dot = Dot(color=WHITE).move_to(axes.c2p(0, 0))
        self.play(Create(axes), run_time=1)
        self.play(Create(curve), MoveAlongPath(dot, curve), run_time=3, rate_func=linear)
        self.wait(1)
