use crate::Result;
pub const DIMENSION: usize = 512;
pub fn normalize(values: &[f32]) -> Result<[f32; DIMENSION]> {
    if values.len() != DIMENSION || !values.iter().all(|x| x.is_finite()) {
        return Err("Semantic vector needs 512 finite values.".into());
    }
    let mut squared = 0f64;
    for &value in values {
        squared += f64::from(value) * f64::from(value);
    }
    let length = squared.sqrt();
    if length <= f64::from_bits(1) {
        return Err("Semantic vector has no length.".into());
    }
    Ok(std::array::from_fn(|i| {
        (f64::from(values[i]) / length) as f32
    }))
}
pub fn quantize(values: &[f32]) -> Result<[i8; DIMENSION]> {
    let normalized = normalize(values)?;
    let maximum = normalized.iter().map(|x| x.abs()).fold(0f32, f32::max);
    // The reference divides as float before promotion to double. Preserve that rounding.
    let scale = f64::from(127f32 / maximum);
    Ok(std::array::from_fn(|i| {
        (f64::from(normalized[i]) * scale)
            .round()
            .clamp(-127., 127.) as i8
    }))
}
pub fn cosine(quantized: &[i8], query: &[f32]) -> Result<f64> {
    if quantized.len() != DIMENSION {
        return Err("Quantized vector needs 512 values.".into());
    }
    let query = normalize(query)?;
    let mut squared = 0f64;
    let mut dot = 0f64;
    for (i, &value) in quantized.iter().enumerate() {
        squared += f64::from(value) * f64::from(value);
        dot += f64::from(f32::from(value) * query[i]);
    }
    if squared <= f64::from_bits(1) {
        return Err("Quantized vector has no length.".into());
    }
    Ok(dot / squared.sqrt())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quantization_matches_all_original_csharp_native_text_vectors() {
        let oracle: serde_json::Value =
            serde_json::from_str(include_str!("../tests/data/csharp-vectors.json")).unwrap();
        for row in oracle["results"].as_array().unwrap() {
            let vector: Vec<f32> = row["embedding"]
                .as_array()
                .unwrap()
                .iter()
                .map(|n| n.as_f64().unwrap() as f32)
                .collect();
            let expected: Vec<i8> = row["quantized"]
                .as_array()
                .unwrap()
                .iter()
                .map(|n| n.as_i64().unwrap() as i8)
                .collect();
            assert_eq!(quantize(&vector).unwrap().as_slice(), expected);
        }
    }
    #[test]
    fn invalid_and_zero_vectors_are_rejected() {
        assert!(normalize(&[0.; DIMENSION]).is_err());
        assert!(normalize(&[1.; 511]).is_err());
        assert!(normalize(&[f32::NAN; DIMENSION]).is_err());
        assert!(normalize(&[f32::INFINITY; DIMENSION]).is_err());
        assert!(cosine(&[0; 512], &[1.; 512]).is_err());
    }
    #[test]
    fn subnormal_and_largest_floats_normalize_without_false_epsilon_or_overflow() {
        for value in [f32::from_bits(1), f32::MAX] {
            let result = normalize(&[value; 512]).unwrap();
            assert!((result.iter().map(|&v| f64::from(v).powi(2)).sum::<f64>() - 1.).abs() < 1e-6);
            assert!(quantize(&[value; 512]).unwrap().iter().all(|&v| v == 127));
        }
    }
    #[test]
    fn antipodal_vectors_keep_signs_and_similarity() {
        let values = std::array::from_fn::<_, 512, _>(|i| if i % 2 == 0 { 1. } else { -1. });
        let quantized = quantize(&values).unwrap();
        assert!(cosine(&quantized, &values).unwrap() > 0.999999);
        let negative = values.map(|x| -x);
        assert!(cosine(&quantized, &negative).unwrap() < -0.999999);
        assert!(!quantized.contains(&-128));
    }
}
