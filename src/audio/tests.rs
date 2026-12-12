use super::*;

impl Mic {
    pub(crate) fn simulated(samples: Vec<f32>, fault: Option<&str>) -> Self {
        let mic = Self {
            stream: None,
            buffer: Buffer::default(),
        };
        mic.feed(&samples);
        if let Some(reason) = fault {
            mic.buffer
                .lock()
                .unwrap()
                .error
                .get_or_insert_with(|| reason.to_owned());
        }
        mic
    }
    pub(crate) fn feed(&self, samples: &[f32]) {
        self.buffer.lock().unwrap().push(samples, 1, RATE as u32);
    }
    pub(crate) fn simulate_suspend(&self) {
        self.buffer.lock().unwrap().last_packet = Some(SystemTime::UNIX_EPOCH);
    }
}

#[test]
fn start_failure_recovers_only_if_backend_already_delivered_frames() {
    let err = || Err(anyhow::anyhow!("device lost during startup"));
    assert!(Mic::simulated(Vec::new(), None).after_start(err()).is_err());
    let mic = Mic::simulated(vec![0.25], None).after_start(err()).unwrap();
    assert!(mic.interrupted());
    assert_eq!(mic.finish().unwrap().samples, [0.25]);
}

#[test]
fn missing_or_ambiguous_selected_input_never_falls_back() {
    let inputs = [("other".to_owned(), 1), ("chosen".to_owned(), 2)];
    assert_eq!(
        selected_device(inputs.clone().into_iter(), "chosen").unwrap(),
        2
    );
    assert!(selected_device(inputs.into_iter(), "missing").is_err());
    let ambiguous = [("chosen".to_owned(), 1), ("chosen".to_owned(), 2)];
    assert!(selected_device(ambiguous.into_iter(), "chosen").is_err());
}

#[test]
fn late_callback_after_discard_cannot_retain_or_collect_audio() {
    let mic = Mic::simulated(vec![0.25], None);
    let callback = mic.buffer.clone();
    drop(mic);
    let mut capture = callback.lock().unwrap();
    capture.push(&[0.75_f32], 1, 16_000);
    assert!(capture.samples.is_empty() && capture.batch.is_empty());
}

#[test]
fn empty_and_malformed_input_fail_safely() {
    assert!(Mic::simulated(Vec::new(), Some("disconnected"))
        .finish()
        .is_err());
    let mic = Mic::simulated(vec![0.25], None);
    mic.buffer.lock().unwrap().push(&[0.9_f32], 2, 16_000);
    assert!(mic.interrupted());
    let take = mic.finish().unwrap();
    assert_eq!(take.samples, [0.25]);
    assert!(take.interruption.unwrap().contains("Invalid audio format"));
}

#[test]
fn suspend_gap_ends_the_take_before_new_callbacks_or_stop() {
    for resumed in [false, true] {
        let mic = Mic::simulated(vec![0.5], None);
        mic.simulate_suspend();
        if resumed {
            mic.feed(&[0.875]);
        }
        let take = mic.finish().unwrap();
        assert!(take.interruption.is_some());
        assert_eq!(take.samples, [0.5]);
    }
}

#[test]
fn bad_callback_does_not_corrupt_good_samples() {
    let mic = Mic::simulated(vec![0.75], None);
    mic.feed(&[f32::NAN]);
    mic.feed(&[0.875]);
    let take = mic.finish().unwrap();
    assert!(take.interruption.is_some());
    assert_eq!(take.samples, [0.75]);
}

#[test]
fn unplug_at_stop_keeps_partial_audio() {
    let mic = Mic::simulated(vec![0.5, -0.25], Some("disconnected"));
    mic.feed(&[0.875]); // A late callback must not revive an interrupted take.
    let take = mic.finish().expect("lost the samples on disconnect");
    assert_eq!(take.samples, [0.5, -0.25]);
    assert_eq!(take.interruption.as_deref(), Some("disconnected"));
}
