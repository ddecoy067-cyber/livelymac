"""Animated preset scenes, drawn with Core Animation.

Every scene is a CALayer tree, with the same colours, shapes and motion as the
first version of the app.
"""

from __future__ import annotations

import math

import objc
from AppKit import (
    NSColor,
    NSGradient,
    NSImage,
    NSMakePoint,
    NSMakeRect,
    NSMakeSize,
    NSValue,
    NSView,
    NSZeroPoint,
)
from Quartz import (
    CABasicAnimation,
    CACurrentMediaTime,
    CAEmitterCell,
    CAEmitterLayer,
    CAGradientLayer,
    CAKeyframeAnimation,
    CALayer,
    CAMediaTimingFunction,
    CATransaction,
    kCAMediaTimingFunctionEaseInEaseOut,
)

INFINITY = float("inf")


def srgb(red: float, green: float, blue: float, alpha: float = 1.0):
    return NSColor.colorWithSRGBRed_green_blue_alpha_(red, green, blue, alpha)


def _cg(color):
    return color.CGColor()


def rect(x: float, y: float, width: float, height: float):
    return NSMakeRect(x, y, width, height)


def point(x: float, y: float):
    return NSMakePoint(x, y)


def size(width: float, height: float):
    return NSMakeSize(width, height)


def _gradient(colors, locations, start, end, radial: bool = False) -> CAGradientLayer:
    layer = CAGradientLayer.layer()
    layer.setColors_([_cg(color) for color in colors])
    layer.setLocations_(list(locations))
    layer.setStartPoint_(point(*start))
    layer.setEndPoint_(point(*end))
    if radial:
        layer.setType_("radial")
    return layer


def _dot_image(diameter: float, color):
    side = max(4, int(round(diameter)))
    image = NSImage.alloc().initWithSize_(size(side, side))
    image.lockFocus()
    gradient = NSGradient.alloc().initWithColors_(
        [color, color.colorWithAlphaComponent_(0.0)]
    )
    gradient.drawInRect_relativeCenterPosition_(
        rect(0, 0, side, side), point(0.5, 0.5)
    )
    image.unlockFocus()
    return image.CGImageForProposedRect_context_hints_(None, None, None)


def _streak_image(width: float, height: float):
    w, h = max(1, int(round(width))), max(2, int(round(height)))
    image = NSImage.alloc().initWithSize_(size(w, h))
    image.lockFocus()
    gradient = NSGradient.alloc().initWithColors_(
        [NSColor.clearColor(), NSColor.whiteColor(), NSColor.clearColor()]
    )
    gradient.drawInRect_angle_(rect(0, 0, w, h), 90)
    image.unlockFocus()
    return image.CGImageForProposedRect_context_hints_(None, None, None)


def _keyframe(key_path: str, values, key_times, duration: float) -> CAKeyframeAnimation:
    animation = CAKeyframeAnimation.animationWithKeyPath_(key_path)
    animation.setValues_(values)
    animation.setKeyTimes_(key_times)
    animation.setDuration_(duration)
    animation.setRepeatCount_(INFINITY)
    animation.setTimingFunction_(
        CAMediaTimingFunction.functionWithName_(kCAMediaTimingFunctionEaseInEaseOut)
    )
    return animation


def _breathe(key_path: str, start: float, end: float, duration: float) -> CABasicAnimation:
    animation = CABasicAnimation.animationWithKeyPath_(key_path)
    animation.setFromValue_(start)
    animation.setToValue_(end)
    animation.setDuration_(duration)
    animation.setAutoreverses_(True)
    animation.setRepeatCount_(INFINITY)
    animation.setTimingFunction_(
        CAMediaTimingFunction.functionWithName_(kCAMediaTimingFunctionEaseInEaseOut)
    )
    return animation


class PresetScene:
    def __init__(self) -> None:
        self.root = CALayer.layer()
        self.root.setBackgroundColor_(_cg(NSColor.blackColor()))
        self.root.setMasksToBounds_(True)
        self._frozen_at = None
        self.build()

    def build(self) -> None:
        pass

    def resize(self, frame) -> None:
        pass

    def set_paused(self, paused: bool) -> None:
        # Freeze the layer clock at the moment of the pause, then move the
        # clock forward by the paused time, so the scene continues where it
        # stopped instead of jumping to another point of the loop.
        if paused:
            if self._frozen_at is None:
                self._frozen_at = self.root.convertTime_fromLayer_(CACurrentMediaTime(), None)
                self.root.setSpeed_(0.0)
                self.root.setTimeOffset_(self._frozen_at)
        else:
            if self._frozen_at is not None:
                now = CACurrentMediaTime()
                self.root.setSpeed_(1.0)
                self.root.setTimeOffset_(0.0)
                self.root.setBeginTime_(0.0)
                self.root.setBeginTime_(now - self._frozen_at)
                self._frozen_at = None

    def stop(self) -> None:
        self.root.removeAllAnimations()
        for layer in self.root.sublayers() or []:
            layer.removeAllAnimations()
            for child in layer.sublayers() or []:
                child.removeAllAnimations()


# ---------------------------------------------------------------- aurora
class AuroraScene(PresetScene):
    SPECS = (
        (srgb(0.16, 0.95, 0.66, 0.55), (0.26, 0.66), 0.62),
        (srgb(0.28, 0.46, 1.00, 0.45), (0.74, 0.54), 0.72),
        (srgb(0.62, 0.26, 1.00, 0.34), (0.52, 0.24), 0.56),
    )

    def build(self) -> None:
        base = _gradient(
            [srgb(0.01, 0.05, 0.07), srgb(0.02, 0.16, 0.14), srgb(0.01, 0.03, 0.06)],
            (0, 0.55, 1),
            (0.5, 0),
            (0.5, 1),
        )
        self.root.addSublayer_(base)
        self.blobs = []
        for color, center, radius in self.SPECS:
            layer = _gradient(
                [color, color.colorWithAlphaComponent_(0.0)],
                (0, 1),
                (0.5, 0.5),
                (1, 1),
                radial=True,
            )
            layer.setCompositingFilter_("screenBlendMode")
            self.root.addSublayer_(layer)
            self.blobs.append((layer, center, radius))

    def resize(self, frame) -> None:
        width, height = frame.size.width, frame.size.height
        if width <= 0 or height <= 0:
            return
        CATransaction.begin()
        CATransaction.setDisableActions_(True)
        self.root.sublayers()[0].setFrame_(rect(0, 0, width, height))
        diameter = max(width, height)
        for layer, center, radius in self.blobs:
            side = diameter * radius
            layer.setBounds_(rect(0, 0, side, side))
            layer.setPosition_(point(width * center[0], height * center[1]))
        CATransaction.commit()

        for index, (layer, center, _radius) in enumerate(self.blobs):
            ox, oy = width * center[0], height * center[1]
            dx, dy = width * 0.12, height * 0.10
            drift = _keyframe(
                "position",
                [
                    NSValue.valueWithPoint_(point(ox, oy)),
                    NSValue.valueWithPoint_(point(ox + dx, oy + dy)),
                    NSValue.valueWithPoint_(point(ox - dx * 0.6, oy + dy * 1.4)),
                    NSValue.valueWithPoint_(point(ox + dx * 0.4, oy - dy)),
                    NSValue.valueWithPoint_(point(ox, oy)),
                ],
                [0, 0.28, 0.55, 0.8, 1],
                30 + index * 6,
            )
            layer.addAnimation_forKey_(drift, "drift")
            layer.addAnimation_forKey_(
                _breathe("opacity", 0.55, 1.0, 6 + index * 2), "breathe"
            )


# ---------------------------------------------------------------- nebula
class NebulaScene(PresetScene):
    SPECS = (
        (srgb(0.48, 0.18, 0.95, 0.7), (0.38, 0.55), 1.05),
        (srgb(0.15, 0.45, 1.00, 0.55), (0.68, 0.60), 0.95),
        (srgb(0.95, 0.25, 0.70, 0.45), (0.55, 0.30), 0.80),
    )

    def build(self) -> None:
        base = _gradient(
            [srgb(0.02, 0.01, 0.05), srgb(0.10, 0.02, 0.18), srgb(0.01, 0.02, 0.08)],
            (0, 0.5, 1),
            (0.1, 0.2),
            (0.9, 1),
        )
        self.root.addSublayer_(base)
        self.clouds = []
        for color, center, spread in self.SPECS:
            layer = _gradient(
                [
                    color,
                    color.colorWithAlphaComponent_(0.35),
                    color.colorWithAlphaComponent_(0.0),
                ],
                (0, 0.45, 1),
                (0.5, 0.5),
                (1, 1),
                radial=True,
            )
            layer.setCompositingFilter_("screenBlendMode")
            self.root.addSublayer_(layer)
            self.clouds.append((layer, center, spread))

        spin = CABasicAnimation.animationWithKeyPath_("transform.rotation.z")
        spin.setFromValue_(0)
        spin.setToValue_(math.pi * 2)
        spin.setDuration_(240)
        spin.setRepeatCount_(INFINITY)
        self.root.addAnimation_forKey_(spin, "spin")

    def resize(self, frame) -> None:
        width, height = frame.size.width, frame.size.height
        if width <= 0 or height <= 0:
            return
        CATransaction.begin()
        CATransaction.setDisableActions_(True)
        self.root.sublayers()[0].setFrame_(rect(0, 0, width, height))
        side = max(width, height) * 1.6
        for layer, center, spread in self.clouds:
            layer.setBounds_(rect(0, 0, side * spread, side * spread))
            layer.setPosition_(point(width * center[0], height * center[1]))
        CATransaction.commit()


# ---------------------------------------------------------------- emitters
class EmitterScene(PresetScene):
    """A background gradient plus one or more particle cells."""

    BACKGROUND = ((0.02, 0.03, 0.04), (0.06, 0.10, 0.13), (0.02, 0.03, 0.05))
    START = (0.5, 1)
    END = (0.5, 0)
    SHAPE = "line"
    MODE = "surface"
    POSITION = (0.5, 1.0)
    WIDTH_SCALE = 1.1
    HEIGHT_IS_RELATIVE = False

    def build(self) -> None:
        base = _gradient(
            [srgb(*row) for row in self.BACKGROUND], (0, 0.6, 1), self.START, self.END
        )
        self.root.addSublayer_(base)
        self.emitter = CAEmitterLayer.layer()
        self.emitter.setEmitterShape_(self.SHAPE)
        self.emitter.setEmitterMode_(self.MODE)
        self.emitter.setRenderMode_("additive")
        self.emitter.setEmitterCells_(self.cells())
        self.root.addSublayer_(self.emitter)

    def cells(self):
        return []

    def resize(self, frame) -> None:
        width, height = frame.size.width, frame.size.height
        if width <= 0 or height <= 0:
            return
        emitter_height = height if self.HEIGHT_IS_RELATIVE else 1.0
        CATransaction.begin()
        CATransaction.setDisableActions_(True)
        self.root.sublayers()[0].setFrame_(rect(0, 0, width, height))
        self.emitter.setFrame_(rect(0, 0, width, height))
        self.emitter.setEmitterPosition_(
            point(width * self.POSITION[0], height * self.POSITION[1])
        )
        self.emitter.setEmitterSize_(size(width * self.WIDTH_SCALE, emitter_height))
        CATransaction.commit()


class StarfieldScene(EmitterScene):
    BACKGROUND = ((0.008, 0.011, 0.03), (0.02, 0.03, 0.08), (0.008, 0.011, 0.03))
    SHAPE = "rectangle"
    MODE = "points"
    POSITION = (0.5, 0.5)
    WIDTH_SCALE = 1.0
    HEIGHT_IS_RELATIVE = True

    def cells(self):
        rows = []
        for diameter, birth, scale, speed in (
            (8, 1.4, 0.06, 7),
            (5, 2.2, 0.035, 5),
            (12, 0.4, 0.08, 9),
        ):
            cell = CAEmitterCell.emitterCell()
            cell.setContents_(_dot_image(diameter, NSColor.whiteColor()))
            cell.setBirthRate_(birth)
            cell.setLifetime_(45)
            cell.setLifetimeRange_(25)
            cell.setVelocity_(speed)
            cell.setVelocityRange_(speed)
            cell.setEmissionRange_(math.pi * 2)
            cell.setScale_(scale)
            cell.setScaleRange_(scale * 0.7)
            rows.append(cell)
        return rows


class RainScene(EmitterScene):
    def cells(self):
        cell = CAEmitterCell.emitterCell()
        cell.setContents_(_streak_image(3, 30))
        cell.setBirthRate_(70)
        cell.setLifetime_(2.5)
        cell.setVelocity_(1000)
        cell.setVelocityRange_(250)
        cell.setEmissionLongitude_(-math.pi / 2)
        cell.setEmissionRange_(0.06)
        cell.setScale_(0.7)
        cell.setScaleRange_(0.4)
        cell.setAlphaSpeed_(-0.35)
        cell.setColor_(_cg(srgb(0.55, 0.70, 0.85, 0.45)))
        cell.setYAcceleration_(-350)
        return [cell]


class SnowScene(EmitterScene):
    def cells(self):
        rows = []
        for diameter, birth, speed, scale in (
            (8, 5, 55, 0.05),
            (12, 2.4, 35, 0.08),
            (5, 3, 75, 0.03),
        ):
            cell = CAEmitterCell.emitterCell()
            cell.setContents_(_dot_image(diameter, NSColor.whiteColor()))
            cell.setBirthRate_(birth)
            cell.setLifetime_(45)
            cell.setLifetimeRange_(20)
            cell.setVelocity_(speed)
            cell.setVelocityRange_(speed * 0.4)
            cell.setEmissionLongitude_(-math.pi / 2)
            cell.setEmissionRange_(math.pi / 4)
            cell.setScale_(scale)
            cell.setScaleRange_(scale * 0.6)
            cell.setAlphaSpeed_(-0.02)
            cell.setXAcceleration_(14)
            cell.setYAcceleration_(-4)
            rows.append(cell)
        return rows


class BokehScene(EmitterScene):
    BACKGROUND = ((0.05, 0.03, 0.02), (0.18, 0.09, 0.04), (0.03, 0.02, 0.02))
    START = (0.2, 0.1)
    END = (0.8, 1)
    SHAPE = "rectangle"
    MODE = "outline"
    POSITION = (0.5, 0.5)
    WIDTH_SCALE = 1.2
    HEIGHT_IS_RELATIVE = True

    def cells(self):
        rows = []
        for color, scale, birth in (
            (srgb(1.0, 0.76, 0.42, 0.35), 2.2, 1.2),
            (srgb(1.0, 0.48, 0.36, 0.30), 1.5, 1.6),
            (srgb(1.0, 0.92, 0.65, 0.25), 3.0, 0.7),
        ):
            cell = CAEmitterCell.emitterCell()
            cell.setContents_(_dot_image(64, NSColor.whiteColor()))
            cell.setColor_(_cg(color))
            cell.setBirthRate_(birth)
            cell.setLifetime_(40)
            cell.setLifetimeRange_(15)
            cell.setVelocity_(14)
            cell.setVelocityRange_(10)
            cell.setEmissionRange_(math.pi * 2)
            cell.setScale_(scale)
            cell.setScaleRange_(scale * 0.5)
            cell.setAlphaSpeed_(-0.015)
            rows.append(cell)
        return rows


class LavaScene(EmitterScene):
    BACKGROUND = ((0.02, 0.01, 0.01), (0.16, 0.03, 0.02), (0.02, 0.01, 0.02))
    START = (0.5, 0)
    END = (0.5, 1)
    POSITION = (0.5, 0.0)

    def cells(self):
        rows = []
        for color, scale, birth in (
            (srgb(1.0, 0.38, 0.08, 0.40), 2.0, 1.4),
            (srgb(1.0, 0.72, 0.30, 0.30), 1.3, 1.0),
        ):
            cell = CAEmitterCell.emitterCell()
            cell.setContents_(_dot_image(64, NSColor.whiteColor()))
            cell.setColor_(_cg(color))
            cell.setBirthRate_(birth)
            cell.setLifetime_(22)
            cell.setLifetimeRange_(10)
            cell.setVelocity_(26)
            cell.setVelocityRange_(16)
            cell.setEmissionLongitude_(math.pi / 2)
            cell.setEmissionRange_(0.5)
            cell.setScale_(scale)
            cell.setScaleRange_(scale * 0.5)
            cell.setAlphaSpeed_(-0.02)
            rows.append(cell)
        return rows


SCENES = {
    "starfield": StarfieldScene,
    "nebula": NebulaScene,
    "rain": RainScene,
    "snow": SnowScene,
    "bokeh": BokehScene,
    "lava": LavaScene,
}


def make_scene(preset_id: str) -> PresetScene:
    return SCENES.get(preset_id, AuroraScene)()


# ---------------------------------------------------------------- view
class PresetSurfaceView(NSView):
    """A view that holds one scene and resizes it with the window."""

    def initWithPreset_frame_(self, preset_id, frame):
        self = objc.super(PresetSurfaceView, self).initWithFrame_(frame)
        if self is None:
            return None
        self._scene = make_scene(preset_id)
        self.setWantsLayer_(True)
        root = CALayer.layer()
        root.setMasksToBounds_(True)
        root.setBackgroundColor_(_cg(NSColor.blackColor()))
        self.setLayer_(root)
        root.addSublayer_(self._scene.root)
        self._scene.root.setFrame_(rect(0, 0, frame.size.width, frame.size.height))
        self._scene.resize(frame)
        return self

    def layout(self):
        objc.super(PresetSurfaceView, self).layout()
        frame = self.bounds()
        if frame.size.width <= 0 or frame.size.height <= 0:
            return
        CATransaction.begin()
        CATransaction.setDisableActions_(True)
        self._scene.root.setFrame_(rect(0, 0, frame.size.width, frame.size.height))
        CATransaction.commit()
        self._scene.resize(frame)

    def setScenePaused_(self, paused):
        self._scene.set_paused(bool(paused))

    def stopScene(self):
        self._scene.stop()
