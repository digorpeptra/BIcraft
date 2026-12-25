//! Generated models written as TMSL and read back: the same model, the same bytes
//! (`testsupport/gen_model.rs`).

#[path = "../../../testsupport/gen_model.rs"]
mod gen_model;
#[path = "../../../testsupport/gen_values.rs"]
mod gen_values;

#[test]
fn generated_models_read_back_equal() {
    gen_model::run(400, gen_model::TMSL, |model| {
        let text = bicraft_tmsl::write(model);
        let back = bicraft_tmsl::read(&text).map_err(|e| e.to_string())?;
        gen_model::same(model, &back)?;
        if bicraft_tmsl::write(&back) != text {
            return Err("the model read back is written with other bytes".into());
        }
        Ok(())
    });
}
