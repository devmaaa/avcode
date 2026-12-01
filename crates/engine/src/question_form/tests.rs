use super::*;

#[test]
fn supported_flat_fields_encode_the_requested_type() {
    for (field, selected, text, expected) in [
        (
            json!({"type":"string","minLength":2}),
            None,
            Some("β🙂"),
            json!("β🙂"),
        ),
        (
            json!({"type":"string","enum":["a","b"]}),
            Some("b"),
            None,
            json!("b"),
        ),
        (json!({"type":"boolean"}), Some("False"), None, json!(false)),
        (
            json!({"type":"number","minimum":0}),
            None,
            Some("2.75"),
            json!(2.75),
        ),
        (json!({"type":"integer"}), None, Some("-3"), json!(-3)),
    ] {
        let (questions, form) =
            QuestionForm::parse(&schema(&field), Some("Choose a setting")).unwrap();
        assert!(questions[0].required);
        let answer = QuestionResponse {
            key: "setting".into(),
            text: text.map(str::to_owned),
            selected: selected.into_iter().map(str::to_owned).collect(),
        };
        assert_eq!(
            form.content(&[answer]).unwrap(),
            json!({"setting":expected})
        );
    }
}

#[test]
fn forms_with_unknown_shapes_and_credentials_are_declined() {
    for field in [
        json!({"type":"object","properties":{"setting":{"type":"string"}}}),
        json!({"type":"array","items":{"type":"object"}}),
        json!({"type":"string","format":"future"}),
        json!({"type":"number","minimum":100,"maximum":99}),
    ] {
        assert!(matches!(
            QuestionForm::parse(&schema(&field), None),
            Err(QuestionProblem::Form)
        ));
    }
    for field in [
        json!({"type":"string","format":"password"}),
        json!({"type":"string","_meta":{"isSecret":true}}),
        json!({"type":"string","description":"Enter a verification code"}),
        json!({"type":"object","properties":{"accessToken":{"type":"string"}}}),
    ] {
        assert!(matches!(
            QuestionForm::parse(&schema(&field), None),
            Err(QuestionProblem::Secret)
        ));
    }
}

fn schema(field: &Value) -> Value {
    json!({"type":"object","properties":{"setting":field},"required":["setting"]})
}
