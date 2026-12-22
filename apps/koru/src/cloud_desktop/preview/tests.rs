// SPDX-License-Identifier: MPL-2.0
use super::*;

#[test]
fn only_current_reader_can_wake_a_visible_card() {
    let bot = Uuid::new_v4();
    let routes = Routes::shared_fixture(Uuid::new_v4(), &[bot]);
    let mut card = Preview::default();
    assert!(card.select(routes.preview(bot)));
    let (cancel, stop) = mpsc::channel();
    let mailbox = Mailbox::default();
    card.reader = Some(Reader {
        socket: Default::default(),
        cancel,
        mailbox: mailbox.clone(),
    });
    let image = ImageBrush::new(ImageData {
        data: Blob::new(Arc::new(vec![0u8; 4])),
        format: ImageFormat::Rgba8,
        alpha_type: ImageAlphaType::Alpha,
        width: 1,
        height: 1,
    });
    *mailbox.lock().unwrap() = Some(image.clone());
    assert!(card.refresh());
    assert!(!card.refresh());
    assert!(card.picture.lock().unwrap().is_some());
    card.show(false, None);
    assert!(stop.try_recv().is_ok());
    *mailbox.lock().unwrap() = Some(image);
    assert!(!card.refresh());
    assert!(!card.select(routes.preview(bot)));
    assert!(card.picture.lock().unwrap().is_some());
    assert!(card.select(None));
    assert!(card.picture.lock().unwrap().is_none());
    assert!(card.revision().is_none());
}
