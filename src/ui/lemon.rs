//! The lemon, computed: a body of revolution from the icon's own outline, met by one ray for each
//! point of the picture and by `SHARP` squared where a border runs through it. One pure function: no
//! 3D engine, no picture files, no state. Lengths are in the lemon's own measure, where the icon's
//! height is about 2.6; colours are linear light until `enc`.

/// The outline: how far the skin is from the axis, from the lower tip `LO` to the upper `HI`.
const LO: f32 = -1.3073;
const HI: f32 = 1.3333;
const N: usize = 80;
/// By the cosine from `LO` to `HI`, so close together at the tips, where the outline turns fastest.
const R: [f32; N + 1] = [
    0.0, 0.0175, 0.0357, 0.0536, 0.0709, 0.0875, 0.1032, 0.1177, 0.1309, 0.1424, 0.1545, 0.1689,
    0.186, 0.2062, 0.2301, 0.2588, 0.2933, 0.3358, 0.3896, 0.4627, 0.5572, 0.6356, 0.7022, 0.7607,
    0.8129, 0.86, 0.9027, 0.9414, 0.9765, 1.0083, 1.037, 1.0625, 1.0852, 1.105, 1.1219, 1.1361,
    1.1476, 1.1563, 1.1624, 1.1657, 1.1664, 1.1643, 1.1596, 1.1522, 1.142, 1.1291, 1.1134, 1.0949,
    1.0735, 1.0491, 1.0216, 0.991, 0.9569, 0.9193, 0.8777, 0.8317, 0.7806, 0.7235, 0.6585, 0.5825,
    0.4915, 0.419, 0.3651, 0.3225, 0.2877, 0.2588, 0.2347, 0.2143, 0.1971, 0.1826, 0.1703, 0.1584,
    0.1448, 0.1298, 0.1134, 0.0961, 0.0779, 0.059, 0.0396, 0.0199, 0.0,
];
type V = [f32; 3];
fn mix(a: f32, b: f32, k: f32) -> f32 {
    a + (b - a) * k
}
fn soft(a: f32, b: f32, x: f32) -> f32 {
    let k = ((x - a) / (b - a)).clamp(0., 1.);
    k * k * (3. - 2. * k)
}
fn dot(a: V, b: V) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn norm(v: V) -> V {
    let l = dot(v, v).sqrt().max(1e-9);
    [v[0] / l, v[1] / l, v[2] / l]
}
const M: usize = 400;
/// The outline again, evenly spaced, so that looking it up costs nothing.
static EVEN: std::sync::LazyLock<[f32; M + 1]> = std::sync::LazyLock::new(|| {
    std::array::from_fn(|k| {
        let u = (1. - 2. * k as f32 / M as f32).acos() / std::f32::consts::PI * N as f32;
        let i = (u as usize).min(N - 1);
        R[i] + (R[i + 1] - R[i]) * (u - i as f32)
    })
});
fn radius(e: &[f32; M + 1], y: f32) -> f32 {
    if y <= LO {
        return y - LO;
    }
    if y >= HI {
        return HI - y;
    }
    let u = (y - LO) / (HI - LO) * M as f32;
    let i = (u as usize).min(M - 1);
    e[i] + (e[i + 1] - e[i]) * (u - i as f32)
}
const SKIN: V = [1., 0.652, 0.0098];
const INK: V = [0.019, 0.0068, 0.0029];
const PINK: V = [1., 0.160, 0.119];
const SHINE: V = [1., 0.875, 0.27];
fn eye(x: f32, y: f32, open: f32, wide: f32) -> f32 {
    let x = x.abs() - 0.4;
    let v = y - 0.24;
    let a = if v > 0. {
        (x.hypot(v) - 0.2).abs()
    } else {
        (x.abs() - 0.2).hypot(v)
    };
    let (rx, ry) = (mix(0.135, 0.2, wide), mix(0.17, 0.25, wide));
    mix(a - 0.1, ((x / rx).hypot((y - 0.29) / ry) - 1.) * rx, open)
}
fn mouth(x: f32, y: f32, open: f32, oh: f32) -> f32 {
    let (s, k) = (x.hypot(y - 0.22), x.atan2(0.22 - y).abs());
    let line = if k < 0.52 {
        (s - 0.5).abs() - 0.055
    } else {
        (x.abs() - 0.52f32.sin() * 0.5).hypot(y - 0.22 + 0.52f32.cos() * 0.5) - 0.055
    };
    let (a, b, top) = (
        mix(0.3, 0.6, open),
        mix(0.12, 0.66, open),
        mix(-0.2, -0.05, open),
    );
    let f = y - top;
    let e = ((x / a).hypot(f / b) - 1.) * a.min(b);
    let h = (0.5 + 0.5 * (e - f) / 0.1).clamp(0., 1.);
    let d = mix(f, e, h) + 0.1 * h * (1. - h);
    mix(
        mix(line, d, soft(0.02, 0.22, open)),
        ((x / 0.17).hypot((y + 0.33) / 0.24) - 1.) * 0.17,
        oh,
    )
}
/// How the lemon looks. Angles are radians; the rest goes from 0.0 to 1.0, `squash` a little either way.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Face {
    /// To the right, and down.
    pub yaw: f32,
    pub pitch: f32,
    pub tilt: f32,
    /// The mouth, from a calm line to the icon's laugh, and as a round "oh" instead.
    pub open: f32,
    pub oh: f32,
    /// The eyes, from the icon's two arches to open ones, and how wide those are.
    pub eyes: f32,
    pub wide: f32,
    /// From standing by in the dark to full light.
    pub lit: f32,
    pub squash: f32,
}

/// What a ray meets; where two neighbours differ runs a border.
const NOTHING: u8 = 0;
const BODY: u8 = 1;
const EYE: u8 = 2;
const MOUTH: u8 = 3;
const TONGUE: u8 = 4;

/// Rays along each side of a point that a border runs through.
const SHARP: usize = 3;

/// `q` as a picture `w` by `h`: RGBA bytes, sRGB, straight alpha.
pub fn render(w: usize, h: usize, q: Face) -> Vec<u8> {
    let ss = SHARP;
    let even = &*EVEN;
    let radius = |y| radius(even, y);
    let s = 3.04 / h as f32;
    let ((sy, cy), (sx, cx), (st, ct)) = (q.yaw.sin_cos(), q.pitch.sin_cos(), q.tilt.sin_cos());
    let (kx, ky) = (1. + q.squash * 0.6, 1. - q.squash);
    let inv = |x: f32, y: f32, z: f32| -> V {
        let a = (x * ct + y * st) / kx;
        let b = (-x * st + y * ct) / ky;
        let (y1, z1) = (b * cx + z * sx, -b * sx + z * cx);
        [a * cy - z1 * sy, y1, a * sy + z1 * cy]
    };
    let d = inv(0., 0., -1.);
    let l = norm(inv(-0.5, 0.68, 0.62));
    let v = inv(0., 0., 1.);
    let hv = norm([l[0] + v[0], l[1] + v[1], l[2] + v[2]]);
    let up = inv(0., 1., 0.);
    let on = mix(0.115, 1., q.lit);
    let ray = |px: f32, py: f32| -> (u8, V) {
        let (x0, y0) = ((px - w as f32 / 2.) * s, (h as f32 / 2. - py) * s + 0.014);
        let far = x0 * x0 + y0 * y0;
        if far > 2.05 {
            return (NOTHING, [0.; 3]);
        }
        let o = inv(x0, y0, (2.07 - far).sqrt() + 0.06);
        let (mut t, mut hit) = (0f32, false);
        let (mut x, mut y, mut z, mut rho) = (0f32, 0f32, 0f32, 0f32);
        for _ in 0..40 {
            if t >= 3.1 {
                break;
            }
            x = o[0] + d[0] * t;
            y = o[1] + d[1] * t;
            z = o[2] + d[2] * t;
            rho = x.hypot(z);
            let f = rho - radius(y);
            if f < 0.004 {
                hit = true;
                break;
            }
            t += (f * 0.8).max(0.004)
        }
        if !hit {
            return (NOTHING, [0.; 3]);
        }
        let slope = (radius(y + 0.02) - radius(y - 0.02)) / 0.04;
        let rr = rho.max(1e-6);
        let mut n = norm([x / rr, (-slope).clamp(-4., 4.), z / rr]);
        let (mut col, mut shine, mut dark, mut what) = (SKIN, 0.34f32, 1f32, BODY);
        if z > 0. {
            let (mo, ey) = (mouth(x, y, q.open, q.oh), eye(x, y, q.eyes, q.wide));
            let near = mo.min(ey);
            if near < 0.07 {
                let f = |a, b| {
                    if mo < ey {
                        mouth(a, b, q.open, q.oh)
                    } else {
                        eye(a, b, q.eyes, q.wide)
                    }
                };
                let (gx, gy) = (
                    (f(x + 0.012, y) - near) / 0.012,
                    (f(x, y + 0.012) - near) / 0.012,
                );
                let e = soft(0.07, 0., near);
                n = norm([n[0] - gx * 0.55 * e, n[1] - gy * 0.55 * e, n[2]]);
                shine *= 1. - 0.7 * e;
                dark = 1. - 0.22 * e
            }
            if ey < 0. {
                col = INK;
                shine = 0.;
                what = EYE
            }
            if mo < 0. {
                col = INK;
                shine = 0.;
                dark = 1.;
                what = MOUTH;
                if q.open > 0.12 || q.oh > 0.3 {
                    let a = mix(0.3, 0.6, q.open);
                    let tr = 0.5 * a / 0.6;
                    let u = [
                        x,
                        y - (mix(-0.3, -0.05, q.open) - mix(0.12, 0.66, q.open) * 1.02),
                        z - 0.52,
                    ];
                    let b = dot(u, d);
                    let disc = b * b - dot(u, u) + tr * tr;
                    if disc > 0. && q.oh < 0.3 {
                        let q2 = -b - disc.sqrt();
                        n = norm([u[0] + d[0] * q2, u[1] + d[1] * q2, u[2] + d[2] * q2]);
                        col = PINK;
                        what = TONGUE;
                        dark =
                            mix(0.72, 1., n[2].clamp(0., 1.)) * (1. - 0.35 * soft(-0.06, 0., mo));
                        shine = 0.04
                    } else {
                        dark = mix(0.55, 0.9, soft(-0.12, 0., mo));
                        n = v
                    }
                }
            }
        }
        let sky = 0.5 + 0.5 * dot(n, up);
        let sun = ((dot(n, l) + 0.32) / 1.32).max(0.).powf(1.25) * 1.02;
        let sp = dot(n, hv).max(0.).powi(34) * shine * q.lit;
        let amb = [
            mix(0.40, 0.30, sky),
            mix(0.265, 0.30, sky),
            mix(0.03, 0.22, sky),
        ];
        let c = [1., 0.985, 0.9];
        (
            what,
            std::array::from_fn(|i| col[i] * (sun * c[i] + amb[i]) * dark * on + SHINE[i] * sp),
        )
    };
    let mut met = vec![0u8; w * h];
    let mut first = vec![[0f32; 3]; w * h];
    let mut out = vec![0u8; w * h * 4];
    let enc = |v: f32| (255. * v.min(1.).powf(1. / 2.2)) as u8;
    for i in 0..w * h {
        let (m, c) = ray((i % w) as f32 + 0.5, (i / w) as f32 + 0.5);
        met[i] = m;
        first[i] = c
    }
    for i in 0..w * h {
        let (x, y, m) = (i % w, i / w, met[i]);
        let border = x > 0 && met[i - 1] != m
            || x < w - 1 && met[i + 1] != m
            || y > 0 && met[i - w] != m
            || y < h - 1 && met[i + w] != m;
        let (mut c, mut cover) = (first[i], if m != NOTHING { 1f32 } else { 0. });
        if border {
            c = [0.; 3];
            cover = 0.;
            for k in 0..ss * ss {
                let (m, a) = ray(
                    x as f32 + ((k % ss) as f32 + 0.5) / ss as f32,
                    y as f32 + ((k / ss) as f32 + 0.5) / ss as f32,
                );
                if m != NOTHING {
                    cover += 1.;
                    c = std::array::from_fn(|j| c[j] + a[j]);
                }
            }
            if cover > 0. {
                c = c.map(|v| v / cover);
            }
            cover /= (ss * ss) as f32
        }
        let [r, g, b] = c.map(enc);
        out[i * 4..i * 4 + 4].copy_from_slice(&[r, g, b, (255. * cover) as u8]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIT: Face = Face {
        yaw: 0.0,
        pitch: 0.0,
        tilt: 0.0,
        open: 0.0,
        oh: 0.0,
        eyes: 0.0,
        wide: 0.0,
        lit: 1.0,
        squash: 0.0,
    };

    /// The colour of the point that far across and down.
    fn at(face: Face, x: f32, y: f32) -> [u8; 4] {
        let (w, h) = (144, 136);
        let i = (y * h as f32) as usize * w + (x * w as f32) as usize;
        render(w, h, face)[i * 4..i * 4 + 4].try_into().unwrap()
    }

    #[test]
    fn it_is_a_yellow_lemon_on_nothing_and_dark_when_it_stands_by() {
        let [r, g, b, a] = at(LIT, 0.5, 0.25);
        assert!(r > 200 && g > 150 && b < 90 && a == 255, "{r} {g} {b} {a}");
        assert_eq!(at(LIT, 0.02, 0.02)[3], 0, "the corner is empty");
        let dark = at(Face { lit: 0.0, ..LIT }, 0.5, 0.25);
        assert!(dark[0] < r / 2 && dark[3] == 255, "{dark:?}");
    }

    #[test]
    fn the_mouth_opens_and_the_head_turns() {
        let laugh = Face { open: 1.0, ..LIT };
        assert!(at(laugh, 0.5, 0.56)[0] < 100, "the open mouth is dark");
        assert!(at(LIT, 0.5, 0.56)[0] > 150, "skin while it is closed");
        assert_ne!(
            render(72, 68, LIT),
            render(72, 68, Face { yaw: 0.5, ..LIT })
        );
    }

    #[test]
    fn no_face_leaves_the_picture_or_breaks_it() {
        for i in 0..64 {
            let on = |bit: usize| if i >> bit & 1 == 1 { 1.0 } else { 0.0 };
            let face = Face {
                yaw: on(0) - 0.5,
                pitch: 0.3 - 0.6 * on(1),
                tilt: 0.1 * on(2),
                open: on(3),
                eyes: on(4),
                wide: on(4),
                oh: on(5),
                lit: 1.0,
                squash: -0.075 * on(3),
            };
            let (w, h) = (72, 68);
            let picture = render(w, h, face);
            assert_eq!(picture.len(), w * h * 4);
            let empty = |i: usize| picture[i * 4 + 3] == 0;
            assert!(
                (0..w).all(|x| empty(x) && empty((h - 1) * w + x)),
                "{face:?}"
            );
        }
    }
}
