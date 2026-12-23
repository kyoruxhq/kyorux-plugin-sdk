use header_auth::HeaderAuth;
use kyorux_plugin::{bindings::kyorux::plugin::types::Snapshot, guest::Instance, prelude::*};

#[test]
fn access_batches_the_credential_removal_only_on_success() {
    let instance = Instance::<HeaderAuth>::default();
    instance.configure(r#"{"keys":["good"]}"#).unwrap();
    let data = Snapshot::Inline((u64::from_le_bytes(*b"\x04\0\0\0good"), 0, 0, 0, 0, 0, 0, 0));
    assert_eq!(instance.access(data), 1);
    assert!(instance.access_outcome().is_none());
    assert_eq!(
        instance.plan().rules[0],
        Change::header(Target::Upstream, "apikey", Action::Clear)
    );

    for (id, data) in (1..).zip([
        b"\xff\xff\xff\xff".as_slice(),
        b"\x03\0\0\0bad",
        b"\x01\0\0\0\xff",
    ]) {
        let word = instance.access(Snapshot::Packed(data.to_vec()));
        assert_eq!(word, 1 << 63 | id);
        let outcome = instance.access_outcome().unwrap();
        assert_eq!(outcome.id, id);
        let (batch, flow) = outcome.result.unwrap();
        assert_eq!(flow, Flow::exit(401, "Unauthorized"));
        assert_eq!(batch.mask, 0);
        assert!(batch.changes.is_empty());
        assert!(instance.access_outcome().is_none());
    }

    // An outcome that the host did not take is gone at the next request.
    instance.access(Snapshot::Packed(b"\xff\xff\xff\xff".to_vec()));
    instance.access(Snapshot::Packed(b"\x04\0\0\0good".to_vec()));
    assert!(instance.access_outcome().is_none());
}

#[test]
fn invalid_config_names_the_unknown_field() {
    let instance = Instance::<HeaderAuth>::default();
    let errors = instance
        .configure(r#"{"keys":[],"unexpected":true}"#)
        .unwrap_err();
    assert!(errors[0].message.contains("unexpected"));
}
