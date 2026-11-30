//! Lossless card edits against the same source parsed and compiled by Studio.
use engine_script::{
    BehaviorRegistry, EventCardGroup, ScriptCardKind, append_say_card_to_handler,
    apply_card_bool_toggle, apply_card_say_edit, build_cards_from_ast, compile_pscript,
};

fn cards(source: &str) -> Vec<EventCardGroup> {
    let compiled = compile_pscript(
        "behaviors/guide.pscript",
        source,
        &BehaviorRegistry::with_patina_defaults(),
    );
    assert!(compiled.is_ok(), "{:?}", compiled.diagnostics);
    build_cards_from_ast(&compiled.ast.unwrap(), source)
}

#[test]
fn appended_say_uses_bound_recipient_original_indentation_and_crlf() {
    let source = concat!(
        "# Le guide 🌿\r\n",
        "object Guide\r\n",
        "\ton interact(visitor)\r\n",
        "\t\t  say \"Déjà là!\" to visitor # greeting\r\n",
        "\t\t  # leave this comment here\r\n",
        "\tend # handler\r\n",
        "end",
    );
    let updated = append_say_card_to_handler(source, cards(source)[0].span, "Par ici, \"Éva\"!");
    let expected = source.replace(
        "\tend # handler",
        "\t\t  say \"Par ici, \\\"Éva\\\"!\" to visitor\r\n\tend # handler",
    );
    assert_eq!(updated, expected);
    assert_eq!(cards(&updated)[0].cards.len(), 2);
}

#[test]
fn append_to_empty_qualified_interact_infers_its_indent() {
    let source = "object Guide\r\n\ton patina.interact(guest)\r\n\tend\r\nend\r\n";
    let updated = append_say_card_to_handler(source, cards(source)[0].span, "Welcome.");
    assert_eq!(
        updated,
        "object Guide\r\n\ton patina.interact(guest)\r\n\t\tsay \"Welcome.\" to guest\r\n\tend\r\nend\r\n"
    );
    assert_eq!(cards(&updated)[0].cards.len(), 1);
}

#[test]
fn grouped_text_and_bool_edits_replace_only_the_literal_token() {
    let source = concat!(
        "object Guide\r\n",
        "\tstate greeted: Bool = false\r\n",
        "\ton interact(visitor)\r\n",
        "\t\tsay (  \"Bonjour, Éva! 🌿\"  ) to visitor # café\r\n",
        "\t\tset greeted = (\t( false )  ) # conserve\r\n",
        "\tend\r\nend\r\n",
    );
    let group = &cards(source)[0];
    let ScriptCardKind::Say {
        literal_span: Some(span),
        ..
    } = group.cards[0].kind
    else {
        panic!("editable Say literal missing");
    };
    assert_eq!(&source[span.start..span.end], "\"Bonjour, Éva! 🌿\"");
    assert_eq!(span.line, 4);
    assert_eq!(span.col, 10);
    assert_eq!(
        span.end_col - span.col,
        "\"Bonjour, Éva! 🌿\"".chars().count() as u32
    );
    let updated = apply_card_say_edit(source, span, "Salut (Éva)! 🌼");
    assert_eq!(
        updated,
        source.replace("Bonjour, Éva! 🌿", "Salut (Éva)! 🌼")
    );
    let updated_group = &cards(&updated)[0];
    let ScriptCardKind::SetState {
        value_span,
        bool_literal: Some(false),
        ..
    } = updated_group.cards[1].kind
    else {
        panic!("editable Bool literal missing");
    };
    assert_eq!(&updated[value_span.start..value_span.end], "false");
    assert!(
        updated[updated_group.cards[1].span.start..updated_group.cards[1].span.end]
            .ends_with(")  )")
    );
    let toggled = apply_card_bool_toggle(&updated, value_span, true);
    assert_eq!(toggled, updated.replace("( false )", "( true )"));
    assert_eq!(cards(&toggled)[0].cards.len(), 2);
}
