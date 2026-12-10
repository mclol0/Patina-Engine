#![cfg(feature = "i18n")]
use engine_text::i18n::{Localizer, Message};
use engine_ui::{DialogueBox, DialogueBoxConfig, Node, UiTree};

#[test]
fn labels_and_dialogue_reformat_when_the_catalog_changes() {
    let mut tree = UiTree::new();
    let menu = tree.add_root(Node::label("", "body"));
    let box_ui = DialogueBox::build(&mut tree, None, &DialogueBoxConfig::default());
    tree.set_message(menu, Message::new("menu"));
    box_ui.set_message(&mut tree, Message::new("line"));
    let mut locale = Localizer::new("en".parse().unwrap());
    locale
        .load("en".parse().unwrap(), "menu = Resume\nline = Hello".into())
        .unwrap();
    locale
        .load("es".parse().unwrap(), "menu = Sigue\nline = Hola".into())
        .unwrap();
    tree.resolve_messages(&locale);
    assert_eq!(tree.label(menu).unwrap().text, "Resume");
    tree.skip_typewriter(box_ui.body);
    tree.resolve_messages(&locale);
    assert!(!box_ui.is_typing(&tree));
    locale.select("es".parse().unwrap());
    tree.resolve_messages(&locale);
    assert_eq!(tree.label(menu).unwrap().text, "Sigue");
    assert_eq!(tree.label(box_ui.body).unwrap().text, "Hola");
    assert!(box_ui.is_typing(&tree));
    box_ui.set_text(&mut tree, "Literal");
    locale.set_pseudo(true);
    tree.resolve_messages(&locale);
    assert_eq!(tree.label(box_ui.body).unwrap().text, "Literal");
    assert_eq!(tree.label(menu).unwrap().text, "［Sïïgüüëë］");
}
