//! Room passwords and the texture lists that travel with a robot.
use arena_net::{lobby::Digest, password::*, session::*, textures::*, *};

fn texture(component: &str, file: &str, digest: Digest, size: usize) -> TextureRef {
    TextureRef {
        component: component.into(),
        file: file.into(),
        digest,
        size: size as u32,
    }
}

#[test]
fn a_password_answer_fits_one_challenge_and_one_join_attempt() {
    let password = RoomPassword::new("  Скрап 42 ").unwrap();
    let answer = password.answer(7, 11);
    assert!(RoomPassword::new("Скрап 42").unwrap().accepts(&answer, 11));
    assert!(!password.accepts(&answer, 12), "replayed by another client");
    let mut other = answer.clone();
    other.challenge = 8;
    assert!(!password.accepts(&other, 11), "replayed in another lobby");
    assert!(!RoomPassword::new("скрап 42").unwrap().accepts(&answer, 11));
    assert!(RoomPassword::new(" \t").is_none());
    assert_eq!(format!("{password:?}"), "RoomPassword(..)");
}

#[test]
fn texture_lists_are_bounded_before_anything_is_downloaded() {
    let list = |t: Vec<TextureRef>| {
        Control::Textures {
            slot: 1,
            textures: t,
        }
        .validate()
    };
    let one = texture("components/axe.txt", "axe.bmp", [1; 32], 100);
    assert_eq!(list(vec![one.clone()]), Ok(()));
    assert_eq!(list(vec![one.clone(), one.clone()]), Err(Error::Conflict));
    let mut resized = texture("components/axe.txt", "b.bmp", [1; 32], 101);
    assert_eq!(
        list(vec![one.clone(), resized.clone()]),
        Err(Error::Conflict)
    );
    resized.size = 100;
    assert_eq!(list(vec![one.clone(), resized]), Ok(()));
    for bad in [
        texture("c", "../axe.bmp", [1; 32], 1),
        texture("c", "..\\axe.bmp", [1; 32], 1),
        texture("c", "", [1; 32], 1),
        texture("", "axe.bmp", [1; 32], 1),
        texture("c", "axe.bmp", [1; 32], 0),
        texture("c", "axe.bmp", [1; 32], MAX_TEXTURE_BYTES + 1),
        texture(&"c".repeat(40_000), "axe.bmp", [1; 32], 1),
    ] {
        assert_eq!(list(vec![bad]), Err(Error::Limit));
    }
    // The same image under several names counts once, different images add up.
    let many = |same: bool| {
        (0..3u8)
            .map(|i| {
                let digest = [if same { 0 } else { i }; 32];
                texture("c", &format!("{i}.bmp"), digest, MAX_TEXTURE_BYTES)
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(list(many(true)), Ok(()));
    assert_eq!(list(many(false)), Err(Error::Limit));
    let crowd = (0..=MAX_ROBOT_TEXTURES)
        .map(|i| texture("c", &format!("{i}.bmp"), [0; 32], 1))
        .collect();
    assert_eq!(list(crowd), Err(Error::Limit));
}

#[test]
fn the_largest_texture_list_fits_one_control_message() {
    let textures = (0..MAX_ROBOT_TEXTURES)
        .map(|i| {
            let mut digest = [0; 32];
            digest[..8].copy_from_slice(&i.to_le_bytes());
            texture(&format!("{i:0>120}"), "a.bmp", digest, 1000)
        })
        .collect::<Vec<_>>();
    let message = Control::Textures { slot: 3, textures };
    message.validate().unwrap();
    let bytes = arena_net::session::encode(&message).unwrap();
    assert_eq!(arena_net::session::decode::<Control>(&bytes), Ok(message));
}
