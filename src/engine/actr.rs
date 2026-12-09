/// Compute ACT-R base-level activation: B_i = ln(sum(max(t_j, 1)^(-d)))
pub fn compute_base_activation(now_ts: i64, access_timestamps: &[i64], decay_d: f32) -> f32 {
    if access_timestamps.is_empty() {
        return 0.0;
    }
    let mut sum = 0.0_f64;
    for &ts in access_timestamps {
        let elapsed = (now_ts - ts).max(1) as f64;
        sum += elapsed.powf(-(decay_d as f64));
    }
    if sum <= 1e-12 {
        return -5.0;
    }
    // Shift into a friendly range around [0.0, 2.0] for fusion with spreading energy
    (sum.ln() as f32 + 5.0).clamp(0.0, 3.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_frequent_beats_old_single() {
        let now = 1_700_000_000;
        let recent = compute_base_activation(now, &[now - 10, now - 120, now - 600], 0.5);
        let old = compute_base_activation(now, &[now - 86400 * 30], 0.5);
        assert!(recent > old);
    }
}
