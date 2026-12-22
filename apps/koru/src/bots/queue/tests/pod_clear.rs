// SPDX-License-Identifier: MPL-2.0
use super::*;

struct Pod {
    pages: Pages,
    sent: RefCell<HashMap<Uuid, Uuid>>,
    interrupt: std::cell::Cell<bool>,
}

impl Service for Pod {
    fn routine(&self, cmd: &R) -> Result<RR, Fault> {
        match cmd {
            R::WaitingCards(_) => self.pages.routine(cmd),
            R::SkipReview {
                id,
                occurrence,
                done: false,
                bot,
            } => {
                assert_eq!(bot.as_uuid(), uuid(2));
                let prior = self.sent.borrow_mut().insert(*occurrence, *id);
                if let Some(old) = prior {
                    assert_eq!(old, *id);
                }
                if self.sent.borrow().len() == 3 && self.interrupt.replace(false) {
                    return Err(Fault::Problem(Problem::Offline));
                }
                let mut item = result(occurrence.as_u128()).card.item;
                item.review = Some("skipped".into());
                Ok(RR::SkippedReview {
                    request: *id,
                    item,
                    replayed: prior.is_some(),
                })
            }
            _ => panic!("unexpected write"),
        }
    }
    fn thread(&self, _: &T) -> Result<TR, Fault> {
        panic!()
    }
}

#[test]
fn clear_freezes_exact_pod_results_before_writing_and_retrying() {
    let mut items: Vec<_> = (1..=18).map(result).collect();
    for item in &mut items {
        item.card.address.result_sequence = None;
    }
    let group =
        crate::bots_hub::summarize_group(Some(uuid(2)), items.iter().map(|o| Mark::Card(o.id())));
    let mut v = view(18);
    let snapshot = Arc::get_mut(v.snapshot.as_mut().unwrap()).unwrap();
    snapshot.waiting.as_mut().unwrap().groups = vec![group];
    let clear = Clear::all(snapshot, uuid(2)).unwrap();
    let mut pod = Pod {
        pages: Pages::new(items),
        sent: Default::default(),
        interrupt: true.into(),
    };
    let pending = clear.request(1, scope(), false);
    pod.pages.items[17] = result(99);
    pod.pages.items[17].card.address.result_sequence = None;
    assert_eq!(pending.run(&pod), Err(Fault::Stale));
    assert!(pod.sent.borrow().is_empty());
    pod.pages.items[17] = result(18);
    pod.pages.items[17].card.address.result_sequence = None;
    assert_eq!(pending.run(&pod), Err(Fault::Problem(Problem::Offline)));
    pod.pages.items.push(result(100));
    pending.clone().run(&pod).unwrap();
    assert_eq!(pod.sent.borrow().len(), 18);
    assert!(!pod.sent.borrow().contains_key(&uuid(100)));
}
