use super::*;
use crate::release::{IMAGE_ROLES, IMAGE_ROLES_V4};

fn images() -> Vec<ImageInput<'static>> {
    IMAGE_ROLES.iter().map(|role| ImageInput { role, reference: format!("ghcr.io/lawyerlabs/linchpin/{role}@sha256:{}", "a".repeat(64)) }).collect()
}

#[test]
fn exact_signed_roles_map_to_fixed_services_without_hosted_signing() {
    let artifact = propose(&images(), &IMAGE_ROLES, r"C:\Linchpin\Data", r"D:\Backups").unwrap();
    assert_eq!(artifact.services().len(), 7);
    let staff = artifact.services().iter().find(|s| s.name() == "tailscale-staff").unwrap();
    let recipient = artifact.services().iter().find(|s| s.name() == "tailscale-recipient").unwrap();
    assert_eq!(staff.image(), recipient.image());
    assert_eq!(staff.role(), "tailscale");
    assert!(artifact.services().iter().all(|s| s.role() != "signing"));
    assert_eq!(
        artifact.services().iter().find(|s| s.name() == "app").unwrap().health(),
        Health::LoopbackHttp { port: 7000, path: "/health", timeout_seconds: 2, deadline_seconds: 30 }
    );
    assert!(artifact.services().iter().filter(|s| s.name() != "app").all(|s| s.health() == Health::Unavailable));
    assert_eq!(staff.network(), Network::StaffSidecar);
    assert_eq!(recipient.network(), Network::RecipientSidecar);
    assert!(!artifact.is_ready_to_apply());
}

#[test]
fn invalid_role_sets_and_image_references_fail_closed() {
    let good = images();
    let check = |images: &[ImageInput<'_>]| propose(images, &IMAGE_ROLES, r"C:\Linchpin\Data", r"D:\Backups").is_err();
    assert!(check(&good[..5]));
    let mut bad = images();
    bad.push(ImageInput { role: "signing", reference: good[0].reference.clone() });
    assert!(check(&bad));
    let mut bad = images();
    bad.swap(0, 1);
    assert!(check(&bad));
    let mut bad = images();
    bad[1].role = "app";
    assert!(check(&bad));
    for reference in [
        "ghcr.io/lawyerlabs/linchpin/auth:latest".to_owned(),
        format!("ghcr.io/elsewhere/auth@sha256:{}", "a".repeat(64)),
        good[0].reference.clone(),
        format!("ghcr.io/lawyerlabs/linchpin/auth@sha256:{}", "A".repeat(64)),
    ] {
        let mut bad = images();
        bad[1].reference = reference;
        assert!(check(&bad));
    }
}

#[test]
fn host_roots_are_explicit_and_separate() {
    let reject = |data, backup| propose(&images(), &IMAGE_ROLES, data, backup).is_err();
    assert!(reject("relative", r"D:\Backups"));
    assert!(reject(r"C:\Data\..\Secrets", r"D:\Backups"));
    assert!(reject(r"C:\Data", r"c:\data\backup"));
    assert!(reject(r"C:\Data\Child", r"c:\data"));
    assert!(reject(r"\\server\share", r"D:\Backups"));
    for path in [r"C:\Data.", r"C:\Data:stream", r"C:\CON", r"C:\a\\b", r"C:\data\."] {
        assert!(reject(path, r"D:\Backups"));
    }
    let artifact = propose(&images(), &IMAGE_ROLES, r"C:\Data", r"C:\Database").unwrap();
    assert!(artifact.mounts().iter().any(|m| m.host() == r"C:\Data\auth"));
    assert!(artifact.mounts().iter().any(|m| m.host() == r"C:\Database"));
}

#[test]
fn schema_4_roles_add_the_plugins_and_draft_services_and_mounts() {
    let mut images = images();
    for role in ["plugins", "draft", "canlii"] {
        images.push(ImageInput { role, reference: format!("ghcr.io/lawyerlabs/linchpin/{role}@sha256:{}", "a".repeat(64)) });
    }
    let artifact = propose(&images, &IMAGE_ROLES_V4, r"C:\Linchpin\Data", r"D:\Backups").unwrap();
    assert_eq!(artifact.services().len(), 9);
    for name in ["plugins", "draft"] {
        let service = artifact.services().iter().find(|s| s.name() == name).unwrap();
        assert_eq!(service.role(), name);
        assert_eq!(service.network(), Network::StaffNamespace);
        assert_eq!(service.health(), Health::Unavailable);
        assert!(artifact.mounts().iter().any(|m| m.service() == name
            && m.host() == format!(r"C:\Linchpin\Data\{name}")
            && m.container() == format!("/var/lib/linchpin/{name}")
            && !m.read_only()));
    }
}
