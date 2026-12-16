//! Full-detail Wavefront OBJ geometry.

#[derive(Clone, Copy, Debug)]
pub(crate) struct Corner {
    /// x right, y up from where it stands, z forward, in the source's own units.
    pub at: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    pub material: usize,
}

pub(crate) type Faces = (Vec<[Corner; 3]>, [f32; 3], [f32; 3]);

pub(crate) fn read(
    mesh: &[u8],
    mut select: impl FnMut(&str, &str) -> Option<usize>,
) -> Option<Faces> {
    fn vector<const N: usize>(fields: &mut std::str::SplitWhitespace<'_>) -> Option<[f32; N]> {
        let mut values = [0.0; N];
        for value in &mut values {
            *value = fields.next()?.parse::<f32>().ok()?;
            if !value.is_finite() {
                return None;
            }
        }
        Some(values)
    }
    fn lookup<const N: usize>(values: &[[f32; N]], field: &str) -> Option<[f32; N]> {
        let index = field.parse::<isize>().ok()?;
        let index = if index < 0 {
            values.len().checked_sub(index.unsigned_abs())?
        } else {
            usize::try_from(index).ok()?.checked_sub(1)?
        };
        values.get(index).copied()
    }
    let mut positions = Vec::new();
    let mut normals = Vec::new();
    let mut uvs = Vec::new();
    let (mut object, mut material) = ("", "");
    let mut faces = Vec::new();
    let (mut low, mut high) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
    for line in std::str::from_utf8(mesh).ok()?.lines() {
        let line = line.split('#').next()?.trim();
        let mut fields = line.split_whitespace();
        match fields.next() {
            Some("v") => positions.push(vector::<3>(&mut fields)?),
            Some("vt") => uvs.push(vector::<2>(&mut fields)?),
            Some("vn") => normals.push(vector::<3>(&mut fields)?),
            Some("o") => object = line.split_once(char::is_whitespace)?.1.trim(),
            Some("usemtl") => material = line.split_once(char::is_whitespace)?.1.trim(),
            Some("f") => {
                let Some(material) = select(object, material) else {
                    continue;
                };
                let mut polygon = Vec::new();
                for field in fields {
                    let mut indices = field.split('/');
                    let at = lookup(&positions, indices.next()?)?;
                    let [u, v] = indices
                        .next()
                        .and_then(|index| lookup(&uvs, index))
                        .unwrap_or([0.5; 2]);
                    let normal = indices
                        .next()
                        .and_then(|index| lookup(&normals, index))
                        .unwrap_or([0.0; 3]);
                    for axis in 0..3 {
                        low[axis] = low[axis].min(at[axis]);
                        high[axis] = high[axis].max(at[axis]);
                    }
                    polygon.push(Corner {
                        at,
                        normal,
                        uv: [u, 1.0 - v],
                        material,
                    });
                }
                if polygon.len() < 3 {
                    return None;
                }
                for edge in polygon[1..].windows(2) {
                    let mut triangle = [polygon[0], edge[0], edge[1]];
                    let [a, b, c] = triangle.map(|corner| corner.at);
                    let u = std::array::from_fn::<_, 3, _>(|axis| b[axis] - a[axis]);
                    let v = std::array::from_fn::<_, 3, _>(|axis| c[axis] - a[axis]);
                    let normal = std::array::from_fn::<_, 3, _>(|axis| {
                        let i = (axis + 1) % 3;
                        let j = (axis + 2) % 3;
                        u[i] * v[j] - u[j] * v[i]
                    });
                    let length = normal[0].hypot(normal[1]).hypot(normal[2]);
                    for corner in &mut triangle {
                        if corner.normal == [0.0; 3] && length > 0.0 {
                            corner.normal = normal.map(|n| n / length);
                        }
                    }
                    faces.push(triangle);
                }
            }
            _ => {}
        }
    }
    if faces.is_empty() {
        return None;
    }
    let origin = [(low[0] + high[0]) * 0.5, low[1], (low[2] + high[2]) * 0.5];
    let centre = |at: [f32; 3]| std::array::from_fn(|axis| at[axis] - origin[axis]);
    for corner in faces.iter_mut().flatten() {
        corner.at = centre(corner.at);
    }
    Some((faces, centre(low), centre(high)))
}

pub(crate) fn decode_map(path: &str, bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    if path.ends_with(".jpg") {
        let picture = image::load_from_memory_with_format(bytes, image::ImageFormat::Jpeg)
            .map_err(|error| error.to_string())?
            .into_rgba8();
        Ok((picture.width(), picture.height(), picture.into_raw()))
    } else {
        crate::ffed3d::decode_png(bytes)
    }
}

/// Diffuse swatches from an original OBJ material library.
pub(crate) fn diffuse(bytes: &[u8]) -> std::collections::BTreeMap<String, [u8; 3]> {
    let mut colours = std::collections::BTreeMap::new();
    let mut material = "";
    for line in String::from_utf8_lossy(bytes).lines() {
        let Some((key, value)) = line.trim().split_once(char::is_whitespace) else {
            continue;
        };
        if key == "newmtl" {
            material = value.trim();
        } else if key == "Kd" {
            let rgb: Vec<_> = value
                .split_whitespace()
                .take(3)
                .filter_map(|value| value.parse::<f32>().ok())
                .collect();
            if let Ok(rgb) = <[f32; 3]>::try_from(rgb) {
                colours.insert(
                    material.to_owned(),
                    rgb.map(|v| {
                        let v = v.clamp(0.0, 1.0);
                        let srgb = if v <= 0.0031308 {
                            12.92 * v
                        } else {
                            1.055 * v.powf(1.0 / 2.4) - 0.055
                        };
                        (srgb * 255.0).round() as u8
                    }),
                );
            }
        }
    }
    colours
}
