struct Frame {
    size: vec2<f32>,
    grid: vec2<f32>,
    paint: vec2<f32>,
    s: f32,
    unit: f32,
    ramp_low: f32,
    ramp_high: f32,
    reach: f32,
    grain: f32,
    grain_scale: f32,
    grain_floor: f32,
    grain_lod: f32,
    core_lift: f32,
    core_drop: f32,
    volume_lit: f32,
    volume_dark: f32,
    spare: f32,
    shadow: vec2<f32>,
    rim: vec2<f32>,
    belly: vec2<f32>,
    rise: vec2<f32>,
}

@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var smooth_filter: sampler;
@group(0) @binding(2) var canvas: texture_2d<f32>;
@group(0) @binding(3) var map_a: texture_2d<f32>;
@group(0) @binding(4) var map_b: texture_2d<f32>;
@group(0) @binding(5) var field_a: texture_2d<f32>;
@group(0) @binding(6) var field_b: texture_2d<f32>;
@group(0) @binding(7) var look_a: texture_2d<f32>;
@group(0) @binding(8) var look_b: texture_2d<f32>;
@group(0) @binding(9) var pad_a: texture_2d<f32>;
@group(0) @binding(10) var pad_b: texture_2d<f32>;
@group(0) @binding(11) var paints_a: texture_2d_array<f32>;
@group(0) @binding(12) var paints_b: texture_2d_array<f32>;
@group(0) @binding(13) var ramps_a: texture_2d<f32>;
@group(0) @binding(14) var ramps_b: texture_2d<f32>;

fn quarter(p: vec2<f32>) -> vec2<f32> {
    return p / 4.0 / frame.grid;
}

fn owns(d: f32) -> f32 {
    return 1.0 - smoothstep(-1.6 * frame.grain_floor, -0.8 * frame.grain_floor, d);
}

fn near(d: f32) -> f32 {
    return 1.0 - smoothstep(0.6 * frame.grain_floor, 1.2 * frame.grain_floor, d);
}

fn alone(room: f32) -> f32 {
    return clamp(room / max(frame.shadow.y, 0.0001), 0.0, 1.0);
}

fn pace(t: f32, room: f32) -> f32 {
    return mix(t, pow(t, frame.grain_scale), alone(room));
}

fn swell(t: f32, room: f32) -> f32 {
    return mix(pow(t, 0.7), pow(t, frame.grain_scale), alone(room));
}

fn puff(map: texture_2d<f32>, p: vec2<f32>, own: f32, turn: f32) -> f32 {
    if (turn <= 0.01 || own > 0.2) {
        return own;
    }
    let reach = 0.22 * frame.unit;
    let east = textureSampleLevel(map, smooth_filter, quarter(p + vec2<f32>(reach, 0.0)), 0.0).r;
    let west = textureSampleLevel(map, smooth_filter, quarter(p - vec2<f32>(reach, 0.0)), 0.0).r;
    let south = textureSampleLevel(map, smooth_filter, quarter(p + vec2<f32>(0.0, reach)), 0.0).r;
    let north = textureSampleLevel(map, smooth_filter, quarter(p - vec2<f32>(0.0, reach)), 0.0).r;
    return mix(own, (east + west + south + north) / 4.0, turn);
}

fn coarse(p: vec2<f32>) -> vec2<f32> {
    return p / 16.0 / frame.paint;
}

fn seek(map: texture_2d<f32>, row: i32, count: i32, want: f32, start: f32) -> f32 {
    var q = start;
    for (var k = 0; k < 2; k = k + 1) {
        let g = clamp(q - 0.5, 0.0, f32(count - 1));
        let i = min(i32(g), max(count - 2, 0));
        let a = textureLoad(map, vec2<i32>(i, row), 0).r;
        let slope = textureLoad(map, vec2<i32>(min(i + 1, count - 1), row), 0).r - a;
        if (slope != 0.0) {
            q = q + (want - (a + slope * (g - f32(i)))) / slope;
        }
    }
    return q;
}

fn follow(map: texture_2d<f32>, pixel: vec2<i32>, seen: vec2<f32>, uv: vec2<f32>, p: vec2<f32>) -> vec2<f32> {
    let count = vec2<i32>(frame.size);
    let lo = max(pixel - vec2<i32>(1), vec2<i32>(0));
    let hi = min(pixel + vec2<i32>(1), count - vec2<i32>(1));
    let rise = vec2<f32>(textureLoad(map, vec2<i32>(hi.x, 0), 0).r - textureLoad(map, vec2<i32>(lo.x, 0), 0).r, textureLoad(map, vec2<i32>(hi.y, 1), 0).r - textureLoad(map, vec2<i32>(lo.y, 1), 0).r);
    let slope = rise / vec2<f32>(max(hi - lo, vec2<i32>(1)));
    let start = p + select(vec2<f32>(0.0), (uv - seen) / slope, slope != vec2<f32>(0.0));
    return vec2<f32>(seek(map, 0, count.x, uv.x, start.x), seek(map, 1, count.y, uv.y, start.y));
}

fn ramp(table: texture_2d<f32>, row: f32, d: f32) -> vec4<f32> {
    let x = clamp((d - frame.ramp_low) / (frame.ramp_high - frame.ramp_low), 0.0, 1.0);
    return textureSampleLevel(table, smooth_filter, vec2<f32>((x * 511.0 + 0.5) / 512.0, (row + 0.5) / 2.0), 0.0);
}

fn over(c: vec4<f32>, color: vec3<f32>, a: f32) -> vec4<f32> {
    let k = clamp(a, 0.0, 1.0);
    return vec4<f32>(color * k + c.rgb * (1.0 - k), k + c.a * (1.0 - k));
}

fn layer(paints: texture_2d_array<f32>, p: vec2<f32>, index: i32) -> vec4<f32> {
    return textureSampleLevel(paints, smooth_filter, coarse(p), index, 0.0);
}

fn grain_hash(x: u32, y: u32) -> f32 {
    var h = (x * 0x8da6b343u) ^ (y * 0xd8163841u);
    h = h ^ (h >> 13u);
    h = h * 0x5bd1e995u;
    h = h ^ (h >> 15u);
    return f32(h >> 8u) / 16777215.0;
}

fn sand_grain(pixel: vec2<u32>) -> f32 {
    return 1.0 + frame.grain * ((grain_hash(pixel.x, pixel.y) - 0.5) + 0.6 * (grain_hash(pixel.x / 2u, pixel.y / 2u) - 0.5));
}

struct Parts {
    shallow: vec4<f32>,
    rest: vec4<f32>,
}

fn parts(looks: texture_2d<f32>, paints: texture_2d_array<f32>, table: texture_2d<f32>, p: vec2<f32>, d: f32, own: f32, picture: vec3<f32>, grain: f32) -> Parts {
    let here = textureSampleLevel(looks, smooth_filter, quarter(p), 0.0);
    let kind = here.r;
    let mark = here.g;
    let broad = here.b;
    let facing = here.a * 2.0 - 1.0;
    let first = ramp(table, 0.0, d);
    let second = ramp(table, 1.0, d);
    let gain = layer(paints, p, 0);
    let sand = layer(paints, p, 2);
    let keep = sand.a * (1.0 - kind);
    var shallow = vec4<f32>(0.0);
    shallow = over(shallow, min(picture * gain.rgb * 4.0, vec3<f32>(1.0)), ramp(table, 0.0, own).r * gain.a);
    var land = vec4<f32>(0.0);
    land = over(land, layer(paints, p, 1).rgb, first.g * mark);
    let body = mix(sand.rgb, layer(paints, p, 3).rgb, first.a) * grain;
    let deeper = 1.0 - broad * max(0.0, 1.0 - 0.373 / max(dot(body, vec3<f32>(0.2126, 0.7152, 0.0722)), 0.0001));
    land = over(land, min(body * deeper, vec3<f32>(1.0)), first.b);
    let shaded = layer(paints, p, 4);
    let lit = layer(paints, p, 5).rgb;
    let deep = layer(paints, p, 6).rgb;
    var tone = mix(shaded.rgb, lit, frame.volume_lit * broad);
    tone = mix(tone, deep, second.b * max(-facing, 0.0) * frame.volume_dark);
    tone = mix(tone, lit, second.g * max(facing, 0.0));
    var cloud = vec4<f32>(0.0);
    cloud = over(cloud, min(tone * (1.0 + mark * frame.core_lift - frame.core_drop), vec3<f32>(1.0)), second.r);
    return Parts(shallow * keep, land * keep + cloud * (shaded.a * kind));
}

fn under(shallow: vec4<f32>, rest: vec4<f32>) -> vec4<f32> {
    return rest + shallow * (1.0 - rest.a);
}

fn encode(c: vec3<f32>) -> vec3<f32> {
    let v = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    return select(1.055 * pow(v, vec3<f32>(1.0 / 2.4)) - 0.055, v * 12.92, v <= vec3<f32>(0.0031308));
}

fn decode(c: vec3<f32>) -> vec3<f32> {
    let v = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    return select(pow((v + 0.055) / 1.055, vec3<f32>(2.4)), v / 12.92, v <= vec3<f32>(0.04045));
}

fn over_picture(picture: vec3<f32>, land: vec4<f32>) -> vec3<f32> {
    let a = clamp(land.a, 0.0, 1.0);
    if (a <= 0.0) {
        return picture;
    }
    let straight = encode(land.rgb / a);
    return decode(straight * a + encode(picture) * (1.0 - a));
}

@vertex
fn cover(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let corner = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(corner * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn draw(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let p = position.xy;
    let pixel = vec2<i32>(p);
    let from_a = vec2<f32>(textureLoad(map_a, vec2<i32>(pixel.x, 0), 0).r, textureLoad(map_a, vec2<i32>(pixel.y, 1), 0).r);
    let from_b = vec2<f32>(textureLoad(map_b, vec2<i32>(pixel.x, 0), 0).r, textureLoad(map_b, vec2<i32>(pixel.y, 1), 0).r);
    let uv = mix(from_a, from_b, frame.s);
    var picture = textureSampleLevel(canvas, smooth_filter, uv, 0.0).rgb;
    let calm_a = textureSampleLevel(pad_a, smooth_filter, quarter(p), 0.0);
    let calm_b = textureSampleLevel(pad_b, smooth_filter, quarter(p), 0.0);
    let weight_a = calm_a.a * (1.0 - frame.s);
    let weight_b = calm_b.a * frame.s;
    let weight = weight_a + weight_b;
    if (weight > 0.0) {
        picture = mix(picture, (calm_a.rgb * weight_a + calm_b.rgb * weight_b) / weight, weight);
    }
    let d_a = textureSampleLevel(field_a, smooth_filter, quarter(p), 0.0).r;
    let d_b = textureSampleLevel(field_b, smooth_filter, quarter(p), 0.0).r;
    if (min(d_a, d_b) > frame.reach) {
        return vec4<f32>(picture, 1.0);
    }
    let here_a = layer(paints_a, p, 7);
    let here_b = layer(paints_b, p, 7);
    let kept_a = layer(paints_a, follow(map_a, pixel, from_a, uv, p), 7).a * min(4.0 * (1.0 - frame.s), 1.0);
    let kept_b = layer(paints_b, follow(map_b, pixel, from_b, uv, p), 7).a * min(4.0 * frame.s, 1.0);
    let guard_a = max(kept_a, kept_b) * (1.0 - here_a.g);
    let guard_b = max(kept_a, kept_b) * (1.0 - here_b.g);
    let grain = sand_grain(vec2<u32>(p));
    var tide = 0.0;
    if (frame.spare <= 0.5) {
        let sky_a = textureSampleLevel(look_a, smooth_filter, quarter(p), 0.0).r * (1.0 - smoothstep(0.5 * frame.reach, frame.reach, d_a)) * (1.0 - here_a.r);
        let sky_b = textureSampleLevel(look_b, smooth_filter, quarter(p), 0.0).r * (1.0 - smoothstep(0.5 * frame.reach, frame.reach, d_b)) * (1.0 - here_b.r);
        tide = clamp(1.0 - max(sky_a, sky_b), 0.0, 1.0);
    }
    var faded = vec4<f32>(0.0);
    if (tide < 1.0) {
        let a = parts(look_a, paints_a, ramps_a, p, d_a, d_a, picture, grain);
        let b = parts(look_b, paints_b, ramps_b, p, d_b, d_b, picture, grain);
        faded = mix(under(a.shallow, a.rest) * (1.0 - guard_a), under(b.shallow, b.rest) * (1.0 - guard_b), frame.s);
    }
    var moved = vec4<f32>(0.0);
    if (tide > 0.0) {
        let core_a = d_a + here_a.b * 2.0;
        let core_b = d_b + here_b.b * 2.0;
        let gains = frame.rise.x > 0.0;
        let loses = frame.rise.y > 0.0;
        let stay = pace(1.0 - frame.s, d_b - core_a - frame.shadow.x);
        let come = pace(frame.s, d_a - core_b - frame.shadow.x);
        let round_a = puff(field_a, p, d_a, here_a.r * alone(d_b - core_a - frame.shadow.x) * (1.0 - stay) * (1.0 - stay) * clamp(core_a / 0.25, 0.0, 1.0));
        let round_b = puff(field_b, p, d_b, here_b.r * alone(d_a - core_b - frame.shadow.x) * (1.0 - come) * (1.0 - come) * clamp(core_b / 0.25, 0.0, 1.0));
        let lift_a = round_a + core_a - d_a;
        let lift_b = round_b + core_b - d_b;
        var d = min(mix(min(d_b, lift_a + frame.shadow.x), round_a, stay), mix(min(d_a, lift_b + frame.shadow.x), round_b, come));
        var own = min(mix(min(d_b, lift_a + frame.ramp_high), round_a, stay), mix(min(d_a, lift_b + frame.ramp_high), round_b, come));
        if (gains) {
            let held_b = select(0.0, d_a - round_b, d_a <= 0.0);
            let risen = swell(frame.s, d_a - core_b - frame.shadow.x);
            d = mix(d, min(d_a, mix(round_b + max(frame.rise.x + frame.shadow.x, held_b), round_b, risen)), here_b.r);
            own = mix(own, min(d_a, mix(round_b + max(frame.rise.x + frame.ramp_high, held_b), round_b, risen)), here_b.r);
        }
        if (loses) {
            let held_a = select(0.0, d_b - round_a, d_b <= 0.0);
            let sunk = swell(1.0 - frame.s, d_b - core_a - frame.shadow.x);
            d = mix(d, min(d_b, mix(round_a + max(frame.rise.y + frame.shadow.x, held_a), round_a, sunk)), here_a.r);
            own = mix(own, min(d_b, mix(round_a + max(frame.rise.y + frame.ramp_high, held_a), round_a, sunk)), here_a.r);
        }
        let in_a = owns(d_a);
        let in_b = owns(d_b);
        var w = in_b * (1.0 - in_a * (1.0 - frame.s)) + (1.0 - in_a) * (1.0 - in_b) * smoothstep(-frame.grain_floor, frame.grain_floor, d_a - d_b);
        w = w * (1.0 - near(d_a) * (1.0 - min(40.0 * frame.s, 1.0)));
        w = 1.0 - (1.0 - w) * (1.0 - near(d_b) * (1.0 - min(40.0 * (1.0 - frame.s), 1.0)));
        let a = parts(look_a, paints_a, ramps_a, p, d, own, picture, grain);
        let b = parts(look_b, paints_b, ramps_b, p, d, own, picture, grain);
        let rest = mix(a.rest, b.rest, w);
        let shallow = mix(a.shallow, b.shallow, frame.s);
        moved = rest * (1.0 - mix(guard_a, guard_b, w)) + shallow * ((1.0 - rest.a) * (1.0 - mix(guard_a, guard_b, frame.s)));
    }
    let land = mix(faded, moved, tide);
    return vec4<f32>(over_picture(picture, land), 1.0);
}
