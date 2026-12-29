//! Compare the same facts as parity/helpers.ts dump. Serializing here would
//! trigger a resend and hide bugs in the replica's dirty tracking.
use super::*;

fn compare_value(a: &Value, b: &Value, seen: &mut Vec<(usize, usize)>) {
    let (Value::Object(left), Value::Object(right)) = (a, b) else {
        assert!(a.same(b), "expected {a:?}, got {b:?}");
        return;
    };
    if let Some((x, y)) = seen
        .iter()
        .find(|(x, y)| *x == left.id() || *y == right.id())
    {
        assert_eq!((*x, *y), (left.id(), right.id()), "object alias changed");
        return;
    }
    seen.push((left.id(), right.id()));
    match (&*left.read(), &*right.read()) {
        (Node::Array(a), Node::Array(b)) | (Node::Set(a), Node::Set(b)) => {
            assert_eq!(a.len(), b.len());
            for (x, y) in a.iter().zip(b) {
                compare_value(x, y, seen);
            }
        }
        (Node::Object(a), Node::Object(b)) => {
            assert_eq!(a.len(), b.len());
            for ((k, x), (l, y)) in a.iter().zip(b) {
                assert_eq!(k, l);
                compare_value(x, y, seen);
            }
        }
        (Node::Map(a), Node::Map(b)) => {
            assert_eq!(a.len(), b.len());
            for ((k, x), (l, y)) in a.iter().zip(b) {
                compare_value(k, l, seen);
                compare_value(x, y, seen);
            }
        }
        _ => panic!("incorrect kind for a shared value"),
    }
}

pub(super) fn assert_same(a: &World, b: &World) -> Result<()> {
    assert_eq!(a.size(), b.size());
    assert_eq!(a.frame(), b.frame());
    assert_eq!(a.entity_cursor(), b.entity_cursor());
    assert_eq!(a.bitflag(), b.bitflag());
    assert_eq!(a.entities(), b.entities());
    assert_eq!(a.removed(), b.removed());
    assert_eq!(a.entity_masks(), b.entity_masks());
    assert_eq!(a.component_list(), b.component_list());
    for &cid in a.component_list() {
        assert_eq!(a.component_layout(cid), b.component_layout(cid));
    }
    let mut seen = Vec::new();
    for id in 0..a.entity_cursor() {
        for cid in [DATA, POS, VEC] {
            for (field, desc) in a.schema(cid).fields.iter().enumerate() {
                if let FieldType::Fixed(_, len) = desc.kind {
                    for i in 0..len {
                        assert_eq!(
                            a.element(cid, id, field, i).to_bits(),
                            b.element(cid, id, field, i).to_bits()
                        );
                    }
                } else {
                    compare_value(
                        &a.read_raw(cid, id, field)?,
                        &b.read_raw(cid, id, field)?,
                        &mut seen,
                    );
                }
            }
        }
    }
    assert_eq!(a.queries().len(), b.queries().len());
    for (q, p) in a.queries().iter().zip(b.queries()) {
        assert_eq!(q.name, p.name);
        assert_eq!(q.members.dense, p.members.dense, "{}", q.name);
        assert_eq!(q.to_remove.dense, p.to_remove.dense, "{}", q.name);
        assert_eq!(q.dirty, p.dirty);
    }
    Ok(())
}
