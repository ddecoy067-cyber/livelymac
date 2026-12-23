//! Animated preset scenes, drawn with Core Animation.
//!
//! Every scene is a tree of Core Animation layers, with the same colours,
//! shapes and motion as the first version of the app.

use std::cell::Cell;
use std::f64::consts::PI;
use std::ptr::null_mut;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::AllocAnyThread;
use objc2_app_kit::{NSColor, NSGradient, NSImage};
use objc2_core_graphics::CGImage;
use objc2_foundation::{NSArray, NSNumber, NSPoint, NSRect, NSSize, NSValue};
use objc2_quartz_core::{
    kCAEmitterLayerAdditive, kCAEmitterLayerLine, kCAEmitterLayerOutline, kCAEmitterLayerPoints,
    kCAEmitterLayerRectangle, kCAEmitterLayerSurface, kCAGradientLayerRadial,
    kCAMediaTimingFunctionEaseInEaseOut, CABasicAnimation, CACurrentMediaTime, CAEmitterCell,
    CAEmitterLayer, CAGradientLayer, CAKeyframeAnimation, CALayer, CAMediaTiming,
    CAMediaTimingFunction, CATransaction,
};

use super::mac::{any_array, as_any, cg_color, ns, number_array, srgb};

fn rect(x: f64, y: f64, width: f64, height: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(width, height))
}

fn point(x: f64, y: f64) -> NSPoint {
    NSPoint::new(x, y)
}

fn ease_in_out() -> Retained<CAMediaTimingFunction> {
    CAMediaTimingFunction::functionWithName(unsafe { kCAMediaTimingFunctionEaseInEaseOut })
}

fn gradient(
    colors: &[Retained<NSColor>],
    locations: &[f64],
    start: (f64, f64),
    end: (f64, f64),
    radial: bool,
) -> Retained<CAGradientLayer> {
    let layer = CAGradientLayer::layer();
    let cgs: Vec<Retained<objc2_core_graphics::CGColor>> =
        colors.iter().map(|color| cg_color(color)).collect();
    let refs: Vec<&AnyObject> = cgs.iter().map(|color| unsafe { as_any(color) }).collect();
    let color_array = unsafe { any_array(&refs) };
    unsafe { layer.setColors(Some(&color_array)) };
    layer.setLocations(Some(&number_array(locations)));
    layer.setStartPoint(point(start.0, start.1));
    layer.setEndPoint(point(end.0, end.1));
    if radial {
        unsafe { layer.setType(kCAGradientLayerRadial) };
    }
    layer
}

#[allow(deprecated)]
fn dot_image(diameter: f64, color: &Retained<NSColor>) -> Retained<CGImage> {
    let side = diameter.round().max(4.0);
    let image = NSImage::initWithSize(NSImage::alloc(), NSSize::new(side, side));
    image.lockFocus();
    let colors = NSArray::from_retained_slice(&[color.clone(), color.colorWithAlphaComponent(0.0)]);
    if let Some(gradient) = NSGradient::initWithColors(NSGradient::alloc(), &colors) {
        gradient.drawInRect_relativeCenterPosition(rect(0.0, 0.0, side, side), point(0.5, 0.5));
    }
    image.unlockFocus();
    unsafe {
        image
            .CGImageForProposedRect_context_hints(null_mut(), None, None)
            .expect("a dot image is always drawable")
    }
}

#[allow(deprecated)]
fn streak_image(width: f64, height: f64) -> Retained<CGImage> {
    let w = width.round().max(1.0);
    let h = height.round().max(2.0);
    let image = NSImage::initWithSize(NSImage::alloc(), NSSize::new(w, h));
    image.lockFocus();
    let colors = NSArray::from_retained_slice(&[
        NSColor::clearColor(),
        NSColor::whiteColor(),
        NSColor::clearColor(),
    ]);
    if let Some(gradient) = NSGradient::initWithColors(NSGradient::alloc(), &colors) {
        gradient.drawInRect_angle(rect(0.0, 0.0, w, h), 90.0);
    }
    image.unlockFocus();
    unsafe {
        image
            .CGImageForProposedRect_context_hints(null_mut(), None, None)
            .expect("a streak image is always drawable")
    }
}

fn keyframe(
    key_path: &str,
    values: &[Retained<NSValue>],
    key_times: &[f64],
    duration: f64,
) -> Retained<CAKeyframeAnimation> {
    let animation = CAKeyframeAnimation::animationWithKeyPath(Some(&ns(key_path)));
    let refs: Vec<&AnyObject> = values
        .iter()
        .map(|value| unsafe { as_any(value) })
        .collect();
    let value_array = unsafe { any_array(&refs) };
    unsafe { animation.setValues(Some(&value_array)) };
    animation.setKeyTimes(Some(&number_array(key_times)));
    animation.setDuration(duration);
    animation.setRepeatCount(f32::INFINITY);
    animation.setTimingFunction(Some(&ease_in_out()));
    animation
}

fn breathe(key_path: &str, start: f64, end: f64, duration: f64) -> Retained<CABasicAnimation> {
    let animation = CABasicAnimation::animationWithKeyPath(Some(&ns(key_path)));
    let from = NSNumber::numberWithDouble(start);
    let to = NSNumber::numberWithDouble(end);
    unsafe {
        animation.setFromValue(Some(as_any(&*from)));
        animation.setToValue(Some(as_any(&*to)));
    }
    animation.setDuration(duration);
    animation.setAutoreverses(true);
    animation.setRepeatCount(f32::INFINITY);
    animation.setTimingFunction(Some(&ease_in_out()));
    animation
}

struct Blob {
    layer: Retained<CAGradientLayer>,
    center: (f64, f64),
    radius: f64,
}

struct Cloud {
    layer: Retained<CAGradientLayer>,
    center: (f64, f64),
    spread: f64,
}

enum Kind {
    Aurora {
        base: Retained<CAGradientLayer>,
        blobs: Vec<Blob>,
    },
    Nebula {
        base: Retained<CAGradientLayer>,
        clouds: Vec<Cloud>,
    },
    Emitter {
        base: Retained<CAGradientLayer>,
        emitter: Retained<CAEmitterLayer>,
        position: (f64, f64),
        width_scale: f64,
        height_relative: bool,
    },
}

/// One animated scene.  `root` is the layer to add to a view.
pub struct PresetScene {
    pub root: Retained<CALayer>,
    kind: Kind,
    frozen_at: Cell<Option<f64>>,
}

impl PresetScene {
    pub fn new(preset_id: &str) -> Self {
        let root = CALayer::layer();
        root.setBackgroundColor(Some(&cg_color(&NSColor::blackColor())));
        root.setMasksToBounds(true);
        let kind = match preset_id {
            "nebula" => build_nebula(),
            "starfield" | "rain" | "snow" | "bokeh" | "lava" => build_emitter(preset_id),
            _ => build_aurora(),
        };
        let scene = Self {
            root,
            kind,
            frozen_at: Cell::new(None),
        };
        scene.attach();
        scene
    }

    fn attach(&self) {
        match &self.kind {
            Kind::Aurora { base, .. } | Kind::Nebula { base, .. } | Kind::Emitter { base, .. } => {
                self.root.addSublayer(base);
            }
        }
        match &self.kind {
            Kind::Aurora { blobs, .. } => {
                for blob in blobs {
                    self.root.addSublayer(&blob.layer);
                }
            }
            Kind::Nebula { clouds, .. } => {
                for cloud in clouds {
                    self.root.addSublayer(&cloud.layer);
                }
            }
            Kind::Emitter { emitter, .. } => self.root.addSublayer(emitter),
        }
    }

    pub fn resize(&self, frame: NSRect) {
        let width = frame.size.width;
        let height = frame.size.height;
        if width <= 0.0 || height <= 0.0 {
            return;
        }
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        match &self.kind {
            Kind::Aurora { base, blobs } => {
                base.setFrame(rect(0.0, 0.0, width, height));
                let diameter = width.max(height);
                for blob in blobs {
                    let side = diameter * blob.radius;
                    blob.layer.setBounds(rect(0.0, 0.0, side, side));
                    blob.layer
                        .setPosition(point(width * blob.center.0, height * blob.center.1));
                }
            }
            Kind::Nebula { base, clouds } => {
                base.setFrame(rect(0.0, 0.0, width, height));
                let side = width.max(height) * 1.6;
                for cloud in clouds {
                    let size = side * cloud.spread;
                    cloud.layer.setBounds(rect(0.0, 0.0, size, size));
                    cloud
                        .layer
                        .setPosition(point(width * cloud.center.0, height * cloud.center.1));
                }
            }
            Kind::Emitter {
                base,
                emitter,
                position,
                width_scale,
                height_relative,
            } => {
                let emitter_height = if *height_relative { height } else { 1.0 };
                base.setFrame(rect(0.0, 0.0, width, height));
                emitter.setFrame(rect(0.0, 0.0, width, height));
                emitter.setEmitterPosition(point(width * position.0, height * position.1));
                emitter.setEmitterSize(NSSize::new(width * width_scale, emitter_height));
            }
        }
        CATransaction::commit();

        if let Kind::Aurora { blobs, .. } = &self.kind {
            for (index, blob) in blobs.iter().enumerate() {
                let ox = width * blob.center.0;
                let oy = height * blob.center.1;
                let dx = width * 0.12;
                let dy = height * 0.10;
                let points = [
                    point(ox, oy),
                    point(ox + dx, oy + dy),
                    point(ox - dx * 0.6, oy + dy * 1.4),
                    point(ox + dx * 0.4, oy - dy),
                    point(ox, oy),
                ];
                let values: Vec<Retained<NSValue>> = points
                    .iter()
                    .map(|value| unsafe { NSValue::valueWithPoint(*value) })
                    .collect();
                let drift = keyframe(
                    "position",
                    &values,
                    &[0.0, 0.28, 0.55, 0.8, 1.0],
                    30.0 + index as f64 * 6.0,
                );
                blob.layer.addAnimation_forKey(&drift, Some(&ns("drift")));
                let breath = breathe("opacity", 0.55, 1.0, 6.0 + index as f64 * 2.0);
                blob.layer
                    .addAnimation_forKey(&breath, Some(&ns("breathe")));
            }
        }
    }

    pub fn set_paused(&self, paused: bool) {
        // Freeze the layer clock at the moment of the pause, then move the
        // clock forward by the paused time, so the scene continues where it
        // stopped instead of jumping to another point of the loop.
        if paused {
            if self.frozen_at.get().is_none() {
                let now = self.root.convertTime_fromLayer(CACurrentMediaTime(), None);
                self.frozen_at.set(Some(now));
                self.root.setSpeed(0.0);
                self.root.setTimeOffset(now);
            }
        } else if let Some(frozen) = self.frozen_at.get() {
            let now = CACurrentMediaTime();
            self.root.setSpeed(1.0);
            self.root.setTimeOffset(0.0);
            self.root.setBeginTime(0.0);
            self.root.setBeginTime(now - frozen);
            self.frozen_at.set(None);
        }
    }

    pub fn stop(&self) {
        self.root.removeAllAnimations();
        if let Some(layers) = unsafe { self.root.sublayers() } {
            for layer in layers.to_vec() {
                layer.removeAllAnimations();
                if let Some(children) = unsafe { layer.sublayers() } {
                    for child in children.to_vec() {
                        child.removeAllAnimations();
                    }
                }
            }
        }
    }
}

fn build_aurora() -> Kind {
    let base = gradient(
        &[
            srgb(0.01, 0.05, 0.07, 1.0),
            srgb(0.02, 0.16, 0.14, 1.0),
            srgb(0.01, 0.03, 0.06, 1.0),
        ],
        &[0.0, 0.55, 1.0],
        (0.5, 0.0),
        (0.5, 1.0),
        false,
    );
    let specs = [
        (srgb(0.16, 0.95, 0.66, 0.55), (0.26, 0.66), 0.62),
        (srgb(0.28, 0.46, 1.00, 0.45), (0.74, 0.54), 0.72),
        (srgb(0.62, 0.26, 1.00, 0.34), (0.52, 0.24), 0.56),
    ];
    let blobs = specs
        .into_iter()
        .map(|(color, center, radius)| {
            let layer = gradient(
                &[color.clone(), color.colorWithAlphaComponent(0.0)],
                &[0.0, 1.0],
                (0.5, 0.5),
                (1.0, 1.0),
                true,
            );
            unsafe {
                let filter = ns("screenBlendMode");
                layer.setCompositingFilter(Some(as_any(&*filter)));
            }
            Blob {
                layer,
                center,
                radius,
            }
        })
        .collect();
    Kind::Aurora { base, blobs }
}

fn build_nebula() -> Kind {
    let base = gradient(
        &[
            srgb(0.02, 0.01, 0.05, 1.0),
            srgb(0.10, 0.02, 0.18, 1.0),
            srgb(0.01, 0.02, 0.08, 1.0),
        ],
        &[0.0, 0.5, 1.0],
        (0.1, 0.2),
        (0.9, 1.0),
        false,
    );
    let specs = [
        (srgb(0.48, 0.18, 0.95, 0.7), (0.38, 0.55), 1.05),
        (srgb(0.15, 0.45, 1.00, 0.55), (0.68, 0.60), 0.95),
        (srgb(0.95, 0.25, 0.70, 0.45), (0.55, 0.30), 0.80),
    ];
    let clouds = specs
        .into_iter()
        .map(|(color, center, spread)| {
            let layer = gradient(
                &[
                    color.clone(),
                    color.colorWithAlphaComponent(0.35),
                    color.colorWithAlphaComponent(0.0),
                ],
                &[0.0, 0.45, 1.0],
                (0.5, 0.5),
                (1.0, 1.0),
                true,
            );
            unsafe {
                let filter = ns("screenBlendMode");
                layer.setCompositingFilter(Some(as_any(&*filter)));
            }
            Cloud {
                layer,
                center,
                spread,
            }
        })
        .collect();
    Kind::Nebula { base, clouds }
}

fn build_emitter(preset_id: &str) -> Kind {
    let (background, start, end, cells): (
        Vec<Retained<NSColor>>,
        (f64, f64),
        (f64, f64),
        Vec<Retained<CAEmitterCell>>,
    ) = match preset_id {
        "starfield" => {
            let cells = [
                (8.0, 1.4, 0.06, 7.0),
                (5.0, 2.2, 0.035, 5.0),
                (12.0, 0.4, 0.08, 9.0),
            ]
            .into_iter()
            .map(|(diameter, birth, scale, speed)| {
                let contents = dot_image(diameter, &NSColor::whiteColor());
                let cell = CAEmitterCell::emitterCell();
                unsafe { cell.setContents(Some(as_any(&*contents))) };
                cell.setBirthRate(birth as f32);
                cell.setLifetime(45.0);
                cell.setLifetimeRange(25.0);
                cell.setVelocity(speed);
                cell.setVelocityRange(speed);
                cell.setEmissionRange(PI * 2.0);
                cell.setScale(scale);
                cell.setScaleRange(scale * 0.7);
                cell
            })
            .collect();
            (
                vec![
                    srgb(0.008, 0.011, 0.03, 1.0),
                    srgb(0.02, 0.03, 0.08, 1.0),
                    srgb(0.008, 0.011, 0.03, 1.0),
                ],
                (0.5, 0.0),
                (0.5, 1.0),
                cells,
            )
        }
        "rain" => {
            let contents = streak_image(3.0, 30.0);
            let cell = CAEmitterCell::emitterCell();
            unsafe { cell.setContents(Some(as_any(&*contents))) };
            cell.setBirthRate(70.0);
            cell.setLifetime(2.5);
            cell.setVelocity(1000.0);
            cell.setVelocityRange(250.0);
            cell.setEmissionLongitude(-PI / 2.0);
            cell.setEmissionRange(0.06);
            cell.setScale(0.7);
            cell.setScaleRange(0.4);
            cell.setAlphaSpeed(-0.35);
            let color = cg_color(&srgb(0.55, 0.70, 0.85, 0.45));
            cell.setColor(Some(&color));
            cell.setYAcceleration(-350.0);
            (
                vec![
                    srgb(0.02, 0.03, 0.04, 1.0),
                    srgb(0.06, 0.10, 0.13, 1.0),
                    srgb(0.02, 0.03, 0.05, 1.0),
                ],
                (0.5, 1.0),
                (0.5, 0.0),
                vec![cell],
            )
        }
        "snow" => {
            let cells = [
                (8.0, 5.0, 55.0, 0.05),
                (12.0, 2.4, 35.0, 0.08),
                (5.0, 3.0, 75.0, 0.03),
            ]
            .into_iter()
            .map(|(diameter, birth, speed, scale)| {
                let contents = dot_image(diameter, &NSColor::whiteColor());
                let cell = CAEmitterCell::emitterCell();
                unsafe { cell.setContents(Some(as_any(&*contents))) };
                cell.setBirthRate(birth as f32);
                cell.setLifetime(45.0);
                cell.setLifetimeRange(20.0);
                cell.setVelocity(speed);
                cell.setVelocityRange(speed * 0.4);
                cell.setEmissionLongitude(-PI / 2.0);
                cell.setEmissionRange(PI / 4.0);
                cell.setScale(scale);
                cell.setScaleRange(scale * 0.6);
                cell.setAlphaSpeed(-0.02);
                cell.setXAcceleration(14.0);
                cell.setYAcceleration(-4.0);
                cell
            })
            .collect();
            (
                vec![
                    srgb(0.02, 0.03, 0.04, 1.0),
                    srgb(0.06, 0.10, 0.13, 1.0),
                    srgb(0.02, 0.03, 0.05, 1.0),
                ],
                (0.5, 1.0),
                (0.5, 0.0),
                cells,
            )
        }
        "bokeh" => {
            let specs = [
                (srgb(1.0, 0.76, 0.42, 0.35), 2.2, 1.2),
                (srgb(1.0, 0.48, 0.36, 0.30), 1.5, 1.6),
                (srgb(1.0, 0.92, 0.65, 0.25), 3.0, 0.7),
            ];
            let cells = specs
                .into_iter()
                .map(|(color, scale, birth)| {
                    let contents = dot_image(64.0, &NSColor::whiteColor());
                    let cell = CAEmitterCell::emitterCell();
                    unsafe { cell.setContents(Some(as_any(&*contents))) };
                    let cg = cg_color(&color);
                    cell.setColor(Some(&cg));
                    cell.setBirthRate(birth as f32);
                    cell.setLifetime(40.0);
                    cell.setLifetimeRange(15.0);
                    cell.setVelocity(14.0);
                    cell.setVelocityRange(10.0);
                    cell.setEmissionRange(PI * 2.0);
                    cell.setScale(scale);
                    cell.setScaleRange(scale * 0.5);
                    cell.setAlphaSpeed(-0.015);
                    cell
                })
                .collect();
            (
                vec![
                    srgb(0.05, 0.03, 0.02, 1.0),
                    srgb(0.18, 0.09, 0.04, 1.0),
                    srgb(0.03, 0.02, 0.02, 1.0),
                ],
                (0.2, 0.1),
                (0.8, 1.0),
                cells,
            )
        }
        _ => {
            // lava
            let specs = [
                (srgb(1.0, 0.38, 0.08, 0.40), 2.0, 1.4),
                (srgb(1.0, 0.72, 0.30, 0.30), 1.3, 1.0),
            ];
            let cells = specs
                .into_iter()
                .map(|(color, scale, birth)| {
                    let contents = dot_image(64.0, &NSColor::whiteColor());
                    let cell = CAEmitterCell::emitterCell();
                    unsafe { cell.setContents(Some(as_any(&*contents))) };
                    let cg = cg_color(&color);
                    cell.setColor(Some(&cg));
                    cell.setBirthRate(birth as f32);
                    cell.setLifetime(22.0);
                    cell.setLifetimeRange(10.0);
                    cell.setVelocity(26.0);
                    cell.setVelocityRange(16.0);
                    cell.setEmissionLongitude(PI / 2.0);
                    cell.setEmissionRange(0.5);
                    cell.setScale(scale);
                    cell.setScaleRange(scale * 0.5);
                    cell.setAlphaSpeed(-0.02);
                    cell
                })
                .collect();
            (
                vec![
                    srgb(0.02, 0.01, 0.01, 1.0),
                    srgb(0.16, 0.03, 0.02, 1.0),
                    srgb(0.02, 0.01, 0.02, 1.0),
                ],
                (0.5, 0.0),
                (0.5, 1.0),
                cells,
            )
        }
    };

    let base = gradient(&background, &[0.0, 0.6, 1.0], start, end, false);
    let emitter = CAEmitterLayer::layer();
    let (shape, mode, position, width_scale, height_relative) = match preset_id {
        "starfield" => (
            unsafe { kCAEmitterLayerRectangle },
            unsafe { kCAEmitterLayerPoints },
            (0.5, 0.5),
            1.0,
            true,
        ),
        "bokeh" => (
            unsafe { kCAEmitterLayerRectangle },
            unsafe { kCAEmitterLayerOutline },
            (0.5, 0.5),
            1.2,
            true,
        ),
        "lava" => (
            unsafe { kCAEmitterLayerLine },
            unsafe { kCAEmitterLayerSurface },
            (0.5, 0.0),
            1.1,
            false,
        ),
        _ => (
            unsafe { kCAEmitterLayerLine },
            unsafe { kCAEmitterLayerSurface },
            (0.5, 1.0),
            1.1,
            false,
        ),
    };
    emitter.setEmitterShape(shape);
    emitter.setEmitterMode(mode);
    unsafe { emitter.setRenderMode(kCAEmitterLayerAdditive) };
    let cell_array = NSArray::from_retained_slice(&cells);
    emitter.setEmitterCells(Some(&cell_array));

    Kind::Emitter {
        base,
        emitter,
        position,
        width_scale,
        height_relative,
    }
}

#[allow(dead_code)]
fn default_emitter_scale() -> f64 {
    1.0
}

#[cfg(test)]
mod tests {
    /// The preset card colours and names live in the platform-free models.
    #[test]
    fn every_scene_id_is_known() {
        for row in super::models::PRESETS {
            assert!(matches!(
                row.id,
                "aurora" | "starfield" | "nebula" | "rain" | "snow" | "bokeh" | "lava"
            ));
        }
    }
}

// Keep the unused-import checker quiet about types only used in signatures.
#[allow(dead_code)]
fn _type_anchors(_: Option<Retained<AnyObject>>, _: Option<NSRect>) {}
