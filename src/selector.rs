//! UiSelector builder + UiObject. Port of `uiautomator2/_selector.py`.
//!
//! A [`Selector`] serializes to the exact JSON shape the device expects:
//! `{ <field>: <value>, …, "mask": <int>, "childOrSibling": [...],
//! "childOrSiblingSelector": [...] }`, where `mask` is the OR of the set fields'
//! bits (table from `_selector.py:17-43`).

use serde_json::{json, Map, Value};

/// The (field-name → mask-bit) table.
const FIELDS: &[(&str, u64)] = &[
    ("text", 0x01),
    ("textContains", 0x02),
    ("textMatches", 0x04),
    ("textStartsWith", 0x08),
    ("className", 0x10),
    ("classNameMatches", 0x20),
    ("description", 0x40),
    ("descriptionContains", 0x80),
    ("descriptionMatches", 0x0100),
    ("descriptionStartsWith", 0x0200),
    ("checkable", 0x0400),
    ("checked", 0x0800),
    ("clickable", 0x1000),
    ("longClickable", 0x2000),
    ("scrollable", 0x4000),
    ("enabled", 0x8000),
    ("focusable", 0x010000),
    ("focused", 0x020000),
    ("selected", 0x040000),
    ("packageName", 0x080000),
    ("packageNameMatches", 0x100000),
    ("resourceId", 0x200000),
    ("resourceIdMatches", 0x400000),
    ("index", 0x800000),
    ("instance", 0x01000000),
];

fn mask_bit(field: &str) -> Option<u64> {
    FIELDS.iter().find(|(k, _)| *k == field).map(|(_, m)| *m)
}

/// A UiSelector specification. Build with the fluent setters, then it serializes
/// via [`Selector::to_value`].
#[derive(Debug, Clone, Default)]
pub struct Selector {
    fields: Map<String, Value>,
    mask: u64,
    child_or_sibling: Vec<String>,
    child_or_sibling_selector: Vec<Selector>,
}

impl Selector {
    /// An empty selector.
    pub fn new() -> Self {
        Self::default()
    }

    /// Set a field by its wire name (e.g. `"text"`). Unknown names are ignored
    /// (the typed setters below cannot produce one).
    pub fn set(&mut self, field: &str, value: Value) -> &mut Self {
        if let Some(bit) = mask_bit(field) {
            self.fields.insert(field.to_string(), value);
            self.mask |= bit;
        }
        self
    }

    /// Append a child selector (`child`).
    pub fn child(mut self, sel: Selector) -> Self {
        self.child_or_sibling.push("child".to_string());
        self.child_or_sibling_selector.push(sel);
        self
    }

    /// Append a sibling selector (`sibling`).
    pub fn sibling(mut self, sel: Selector) -> Self {
        self.child_or_sibling.push("sibling".to_string());
        self.child_or_sibling_selector.push(sel);
        self
    }

    /// Set `instance` on the last child selector, or on self if none
    /// (`update_instance`).
    pub fn update_instance(&mut self, i: i64) {
        if let Some(last) = self.child_or_sibling_selector.last_mut() {
            last.set("instance", json!(i));
        } else {
            self.set("instance", json!(i));
        }
    }

    /// Remove `instance` from the last child selector, or from self if none
    /// (`clear_instance`).
    pub fn clear_instance(&mut self) {
        if let Some(last) = self.child_or_sibling_selector.last_mut() {
            last.clear_instance();
        } else {
            self.fields.remove("instance");
            if let Some(bit) = mask_bit("instance") {
                self.mask &= !bit;
            }
        }
    }

    /// Serialize to the device JSON shape.
    pub fn to_value(&self) -> Value {
        let mut m = self.fields.clone();
        m.insert("mask".to_string(), json!(self.mask));
        m.insert("childOrSibling".to_string(), json!(self.child_or_sibling));
        m.insert(
            "childOrSiblingSelector".to_string(),
            Value::Array(
                self.child_or_sibling_selector
                    .iter()
                    .map(Selector::to_value)
                    .collect(),
            ),
        );
        Value::Object(m)
    }
}

/// Generate string-valued and bool-valued fluent setters.
macro_rules! str_setters {
    ($($method:ident => $field:literal),* $(,)?) => {
        impl Selector {
            $(
                #[doc = concat!("Set `", $field, "`.")]
                pub fn $method(mut self, v: impl Into<String>) -> Self {
                    self.set($field, json!(v.into()));
                    self
                }
            )*
        }
    };
}

macro_rules! bool_setters {
    ($($method:ident => $field:literal),* $(,)?) => {
        impl Selector {
            $(
                #[doc = concat!("Set `", $field, "`.")]
                pub fn $method(mut self, v: bool) -> Self {
                    self.set($field, json!(v));
                    self
                }
            )*
        }
    };
}

str_setters! {
    text => "text",
    text_contains => "textContains",
    text_matches => "textMatches",
    text_starts_with => "textStartsWith",
    class_name => "className",
    class_name_matches => "classNameMatches",
    description => "description",
    description_contains => "descriptionContains",
    description_matches => "descriptionMatches",
    description_starts_with => "descriptionStartsWith",
    package_name => "packageName",
    package_name_matches => "packageNameMatches",
    resource_id => "resourceId",
    resource_id_matches => "resourceIdMatches",
}

bool_setters! {
    checkable => "checkable",
    checked => "checked",
    clickable => "clickable",
    long_clickable => "longClickable",
    scrollable => "scrollable",
    enabled => "enabled",
    focusable => "focusable",
    focused => "focused",
    selected => "selected",
}

impl Selector {
    /// Set `index`.
    pub fn index(mut self, i: i64) -> Self {
        self.set("index", json!(i));
        self
    }

    /// Set `instance`.
    pub fn instance(mut self, i: i64) -> Self {
        self.set("instance", json!(i));
        self
    }

    /// Scope the selector to a specific display id (mask `0` — not a native
    /// `UiSelector` field, interpreted by `u2.apk` `0.5.x`).
    pub fn display_id(mut self, display_id: i64) -> Self {
        self.fields
            .insert("displayId".to_string(), json!(display_id));
        self
    }

    /// Whether this selector already specifies a `displayId`.
    pub fn has_display_id(&self) -> bool {
        self.fields.contains_key("displayId")
    }

    /// Return the configured `displayId` value if set to an integer.
    pub fn display_id_value(&self) -> Option<i64> {
        self.fields.get("displayId").and_then(Value::as_i64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serializes_with_mask_and_child_arrays() {
        let sel = Selector::new().text("OK").clickable(true);
        let v = sel.to_value();
        assert_eq!(v["text"], json!("OK"));
        assert_eq!(v["clickable"], json!(true));
        // text(0x01) | clickable(0x1000) = 0x1001
        assert_eq!(v["mask"], json!(0x1001));
        assert_eq!(v["childOrSibling"], json!([]));
        assert_eq!(v["childOrSiblingSelector"], json!([]));
    }

    #[test]
    fn child_nesting_serializes() {
        let sel = Selector::new()
            .class_name("android.widget.ListView")
            .child(Selector::new().text("Item"));
        let v = sel.to_value();
        assert_eq!(v["childOrSibling"], json!(["child"]));
        assert_eq!(v["childOrSiblingSelector"][0]["text"], json!("Item"));
        assert_eq!(v["childOrSiblingSelector"][0]["mask"], json!(0x01));
    }

    #[test]
    fn resource_id_mask() {
        let v = Selector::new().resource_id("android:id/button1").to_value();
        assert_eq!(v["mask"], json!(0x200000));
    }

    #[test]
    fn display_id_keeps_mask_unchanged() {
        let sel = Selector::new().text("Login").display_id(5);
        assert!(sel.has_display_id());
        assert_eq!(sel.display_id_value(), Some(5));
        let v = sel.to_value();
        assert_eq!(v["displayId"], json!(5));
        assert_eq!(v["mask"], json!(0x01));
    }

    #[test]
    fn display_id_value_handles_missing_zero_nonzero_and_non_int() {
        assert_eq!(Selector::new().display_id_value(), None);
        assert_eq!(Selector::new().display_id(0).display_id_value(), Some(0));
        assert_eq!(Selector::new().display_id(5).display_id_value(), Some(5));

        let mut raw = Selector::new();
        raw.fields.insert("displayId".to_string(), json!("5"));
        assert!(raw.has_display_id());
        assert_eq!(raw.display_id_value(), None);
    }

    #[test]
    fn clear_instance_clears_field_and_mask() {
        let mut sel = Selector::new().text("Item").instance(2);
        assert_eq!(sel.to_value()["mask"], json!(0x01 | 0x01000000));
        sel.clear_instance();
        let v = sel.to_value();
        assert!(v.get("instance").is_none());
        assert_eq!(v["mask"], json!(0x01));

        let mut nested = Selector::new()
            .class_name("android.widget.ListView")
            .child(Selector::new().text("Row").instance(3));
        nested.clear_instance();
        let nv = nested.to_value();
        assert!(nv["childOrSiblingSelector"][0].get("instance").is_none());
        assert_eq!(nv["childOrSiblingSelector"][0]["mask"], json!(0x01));
    }
}
