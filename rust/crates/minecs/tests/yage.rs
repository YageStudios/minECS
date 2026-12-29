//! Engine-side contracts exercised without depending on a game, loader or physics engine.
use minecs::*;

#[derive(Default)]
struct Renderer(std::cell::Cell<usize>);
impl DrawSystem for Renderer {
    fn run(&self, _: &World, _: u32) -> Result<()> {
        self.0.set(self.0.get() + 1);
        Ok(())
    }
}

struct InspectDraw;
impl System for InspectDraw {
    fn run_all(&self, w: &mut World, _: usize) -> Result<()> {
        assert!(w.system_entities("Renderer")?.is_empty());
        assert!(w.system_query("Renderer").unwrap().dirty);
        Ok(())
    }
}

#[test]
fn dispatch_uses_local_instances_and_commits_at_the_simulation_boundary() -> Result<()> {
    let mut r = Registry::new();
    r.register(Schema::new("Camera"))?;
    let single = r.define_query(&["Camera"])?;
    let mut draw = SystemDescriptor::draw("Renderer", vec!["Camera".into()], Renderer::default);
    draw.category = 11.;
    draw.depth = 3.;
    r.system(draw)?;
    let mut check = SystemDescriptor::new("Inspect", vec!["Camera".into()], || InspectDraw);
    check.draw = true;
    check.run_empty = true;
    r.system(check)?;

    let mut w = r.create_world(10_000, Default::default())?;
    let peer = r.world()?;
    let renderer = w.get_system("Renderer").unwrap();
    let desc = w.system_descriptor(&renderer).unwrap();
    assert_eq!((desc.depth, desc.category), (3., 11.));
    assert!(peer.system_descriptor(&renderer).is_none());
    assert!(w.get_draw_system_as::<Renderer>("Inspect").is_none());
    let camera = w.add_entity()?;
    w.add_component(0, camera, &Value::Undefined, true)?;
    assert_eq!(single.execute(&mut w)?, [camera]);
    w.run_system("Renderer")?;
    assert_eq!(
        w.get_draw_system_as::<Renderer>("Renderer")
            .unwrap()
            .0
            .get(),
        1
    );
    assert_eq!(
        peer.get_draw_system_as::<Renderer>("Renderer")
            .unwrap()
            .0
            .get(),
        0
    );

    let save = w.serialize_binary()?;
    w.remove_component(0, camera)?;
    w.step_draw()?;
    assert!(single.has(&w, camera));
    assert!(w.system_entities("Renderer")?.is_empty());
    assert!(!w.system_has("Renderer", camera)?);
    assert!(single.has(&w, camera));
    assert!(single.execute(&mut w)?.is_empty());
    assert!(!single.has(&w, camera));
    w.load_binary(&save)?;
    assert_eq!(w.system_entities("Renderer")?, [camera]);
    assert!(w.system_has("Renderer", camera)?);
    assert_eq!(w.system_descriptor(&renderer).unwrap().name, "Renderer");
    Ok(())
}

#[test]
fn hot_defaults_compare_normalized_store_values_before_updating() -> Result<()> {
    let mut r = Registry::new();
    r.register(
        Schema::new("Speed")
            .field(Field::new("scale", FieldType::Float32).default_value(0.1))
            .field(Field::new("owner", FieldType::Entity).nullable_before_type()),
    )?;
    let mut w = r.world()?;
    let cid = w.component_id("Speed")?;
    let authored = Value::object([("owner", Value::Null)]);
    w.schema(cid).validate(&authored)?;
    assert_eq!(authored.get("scale"), Some(0.1.into()));
    let eid = w.add_entity()?;
    w.add_component(cid, eid, &authored, true)?;
    assert_eq!(w.read(cid, eid, 1)?, Value::Null);

    let column = &w.component(cid)?.store.columns[0];
    let mut normalized = TypedArray::new(column.kind().unwrap(), 1);
    normalized.set(0, &authored.get("scale").unwrap())?;
    let original = normalized.get(0);
    assert_ne!(original, 0.1.into());
    assert_eq!(w.read(cid, eid, 0)?, original);
    w.write(cid, eid, 0, &0.2.into())?;
    assert_ne!(w.read(cid, eid, 0)?, original);
    assert_eq!(w.number(cid, eid, 0), 0.2f32 as f64);
    Ok(())
}
