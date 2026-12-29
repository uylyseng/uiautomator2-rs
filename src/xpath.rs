//! XPath engine. Port of `uiautomator2/xpath.py`, pure-Rust.
//!
//! Pipeline: `dump_hierarchy` → [`PageSource`] (parse + rewrite each `<node>`'s
//! `class` attribute into the element tag, so `//android.widget.Button` works) →
//! evaluate. The custom selector DSL (`@id`, `%text%`, `^regex`, plain text) is
//! expanded by [`compile_xpath`]. EXSLT `re:match` (the `^regex` form) is not
//! supported by `sxd-xpath`, so it is handled as a post-filter with the Rust
//! `regex` crate. Query results are extracted into **owned** [`XmlElement`]s to
//! avoid borrowing the parsed document across the API.

use std::sync::LazyLock;
use std::time::{Duration, Instant};

use regex::Regex;
use sxd_document::dom::Element;
use sxd_document::Package;
use sxd_xpath::{Context, Factory, Value as XValue};

use crate::device::Device;
use crate::errors::{Error, Result};

/// Sanitize a class string into a valid XML element name (`safe_xmlstr`).
fn safe_xmlstr(s: &str) -> String {
    static SPECIAL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[$@#&]").unwrap());
    static DOTS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\.+").unwrap());
    let s = s.trim();
    let s = SPECIAL.replace_all(s, ".");
    let s = DOTS.replace_all(&s, ".");
    s.trim_matches('.').to_string()
}

/// kebab-case → camelCase (`convert_to_camel_case`).
pub fn convert_to_camel_case(s: &str) -> String {
    let mut parts = s.split('-');
    let mut out = parts.next().unwrap_or("").to_string();
    for p in parts {
        let mut c = p.chars();
        if let Some(first) = c.next() {
            out.push(first.to_ascii_uppercase());
            out.push_str(c.as_str());
        }
    }
    out
}

/// Quote a string as an XPath literal.
fn quote(s: &str) -> String {
    if !s.contains('\'') {
        format!("'{s}'")
    } else if !s.contains('"') {
        format!("\"{s}\"")
    } else {
        // Fall back to concat() for strings with both quote kinds.
        let parts: Vec<String> = s.split('\'').map(|p| format!("'{p}'")).collect();
        format!("concat({})", parts.join(", \"'\", "))
    }
}

/// A compiled query: a plain XPath, or an EXSLT-regex post-filter.
enum XPathQuery {
    Plain(String),
    Regex(Regex),
}

/// Expand the u2 selector DSL into an [`XPathQuery`] (`strict_xpath`).
fn compile_xpath(xpath: &str) -> Result<XPathQuery> {
    let trimmed = xpath.trim_start_matches('(');
    let q = if trimmed.starts_with('/') {
        XPathQuery::Plain(xpath.trim_end_matches('/').to_string())
    } else if let Some(rest) = xpath.strip_prefix('@') {
        XPathQuery::Plain(format!("//*[@resource-id={}]", quote(rest)))
    } else if xpath.starts_with('^') {
        // Whole string (incl. '^') is the regex, applied to text/desc/resource-id.
        let re = Regex::new(xpath)
            .map_err(|e| Error::XPathElementNotFound(format!("bad regex {xpath:?}: {e}")))?;
        XPathQuery::Regex(re)
    } else if let Some(inner) = xpath.strip_prefix('%').and_then(|s| s.strip_suffix('%')) {
        XPathQuery::Plain(format!(
            "//*[contains(@text, {0}) or contains(@content-desc, {0})]",
            quote(inner)
        ))
    } else if let Some(text) = xpath.strip_prefix('%') {
        // ends-with
        let n = text.chars().count();
        let qt = quote(text);
        XPathQuery::Plain(format!(
            "//*[{0} = substring(@text, string-length(@text) - {1} + 1) or {0} = substring(@content-desc, string-length(@content-desc) - {1} + 1)]",
            qt, n
        ))
    } else if let Some(text) = xpath.strip_suffix('%') {
        // starts-with
        let qt = quote(text);
        XPathQuery::Plain(format!(
            "//*[starts-with(@text, {0}) or starts-with(@content-desc, {0})]",
            qt
        ))
    } else {
        XPathQuery::Plain(format!(
            "//*[@text={0} or @content-desc={0} or @resource-id={0}]",
            quote(xpath)
        ))
    };
    Ok(q)
}

/// An owned snapshot of a matched element.
#[derive(Debug, Clone)]
pub struct XmlElement {
    /// All XML attributes.
    pub attrs: std::collections::HashMap<String, String>,
    /// Absolute path like `/hierarchy/android.widget.FrameLayout[1]/...` (identity).
    pub path: String,
}

impl XmlElement {
    /// Bounds `(left, top, right, bottom)` parsed from `bounds="[l,t][r,b]"`,
    /// preserving negative coordinates for partially off-screen windows.
    pub fn bounds(&self) -> Option<(i64, i64, i64, i64)> {
        static NUM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"-?\d+").unwrap());
        let b = self.attrs.get("bounds")?;
        let nums: Vec<i64> = NUM
            .find_iter(b)
            .filter_map(|m| m.as_str().parse().ok())
            .collect();
        if nums.len() == 4 {
            Some((nums[0], nums[1], nums[2], nums[3]))
        } else {
            None
        }
    }

    /// Point at fractional offsets `(px, py)` across width and height, truncating
    /// toward zero to match `UiObject::center` / upstream `XMLElement.offset`.
    pub fn offset(&self, px: f64, py: f64) -> Option<(i64, i64)> {
        let (l, t, r, b) = self.bounds()?;
        let x = l + ((r - l) as f64 * px) as i64;
        let y = t + ((b - t) as f64 * py) as i64;
        Some((x, y))
    }

    /// Center point.
    pub fn center(&self) -> Option<(i64, i64)> {
        self.offset(0.5, 0.5)
    }

    /// Point at optional fractional `offset` (default `(0.5, 0.5)`), matching
    /// upstream `XMLElement.center(offset=...)`.
    pub fn center_offset(&self, offset: Option<(f64, f64)>) -> Option<(i64, i64)> {
        let (px, py) = offset.unwrap_or((0.5, 0.5));
        self.offset(px, py)
    }

    /// The `text` attribute.
    pub fn text(&self) -> &str {
        self.attrs.get("text").map(String::as_str).unwrap_or("")
    }

    /// An attribute by name.
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.get(name).map(String::as_str)
    }
}

/// A parsed hierarchy, with `<node>` tags rewritten to their `class`.
pub struct PageSource {
    package: Package,
}

impl PageSource {
    /// Parse hierarchy XML (`PageSource.__init__` + `root`).
    pub fn parse(xml: &str) -> Result<Self> {
        static INVISIBLE: LazyLock<Regex> =
            LazyLock::new(|| Regex::new("[\u{200B}-\u{200F}\u{FEFF}]").unwrap());
        let clean = INVISIBLE.replace_all(xml, "");
        let package = sxd_document::parser::parse(&clean)
            .map_err(|e| Error::XPathElementNotFound(format!("xml parse error: {e:?}")))?;
        {
            let doc = package.as_document();
            for child in doc.root().children() {
                if let Some(el) = child.element() {
                    rewrite_tags(el);
                }
            }
        }
        Ok(Self { package })
    }

    /// Evaluate a raw DSL/xpath string against this snapshot (`find_elements`).
    pub fn query(&self, xpath: &str) -> Result<Vec<XmlElement>> {
        let q = compile_xpath(xpath)?;
        self.eval(&q)
    }

    /// Evaluate a compiled query, returning owned elements.
    fn eval(&self, query: &XPathQuery) -> Result<Vec<XmlElement>> {
        let doc = self.package.as_document();
        match query {
            XPathQuery::Plain(xpath) => {
                let factory = Factory::new();
                let expr = factory
                    .build(xpath)
                    .map_err(|e| Error::XPathElementNotFound(format!("bad xpath {xpath:?}: {e}")))?
                    .ok_or_else(|| Error::XPathElementNotFound("empty xpath".into()))?;
                let ctx = Context::new();
                let value = expr
                    .evaluate(&ctx, doc.root())
                    .map_err(|e| Error::XPathElementNotFound(format!("xpath eval: {e}")))?;
                let mut out = Vec::new();
                if let XValue::Nodeset(ns) = value {
                    for node in ns.document_order() {
                        if let Some(el) = node.element() {
                            out.push(extract(el));
                        }
                    }
                }
                Ok(out)
            }
            XPathQuery::Regex(re) => {
                // Post-filter every element on text / content-desc / resource-id.
                let mut out = Vec::new();
                for child in doc.root().children() {
                    if let Some(el) = child.element() {
                        collect_regex(el, re, &mut out);
                    }
                }
                Ok(out)
            }
        }
    }
}

/// Recursively rewrite each element's tag to its sanitized `class` attribute.
fn rewrite_tags(el: Element) {
    let class = el
        .attribute("class")
        .map(|a| a.value().to_string())
        .unwrap_or_default();
    let name = safe_xmlstr(&class);
    if !name.is_empty() {
        el.set_name(name.as_str());
    }
    for child in el.children() {
        if let Some(c) = child.element() {
            rewrite_tags(c);
        }
    }
}

/// Extract an element's attributes + absolute path into an owned [`XmlElement`].
fn extract(el: Element) -> XmlElement {
    let mut attrs = std::collections::HashMap::new();
    for a in el.attributes() {
        attrs.insert(a.name().local_part().to_string(), a.value().to_string());
    }
    XmlElement {
        attrs,
        path: element_path(el),
    }
}

/// Absolute path with per-tag sibling indices (identity key; lxml `getpath` equiv).
fn element_path(el: Element) -> String {
    let mut parts = Vec::new();
    let mut cur = Some(el);
    while let Some(e) = cur {
        let name = e.name().local_part().to_string();
        // 1-based index among same-named preceding siblings.
        let mut idx = 1;
        let mut sib = e.preceding_siblings();
        sib.reverse();
        for s in sib {
            if let Some(se) = s.element() {
                if se.name().local_part() == name {
                    idx += 1;
                }
            }
        }
        parts.push(format!("{name}[{idx}]"));
        cur = e.parent().and_then(|p| p.element());
    }
    parts.reverse();
    format!("/{}", parts.join("/"))
}

/// Recursively collect elements whose text/desc/resource-id matches `re`.
fn collect_regex(el: Element, re: &Regex, out: &mut Vec<XmlElement>) {
    let matches = ["text", "content-desc", "resource-id"].iter().any(|k| {
        el.attribute(*k)
            .map(|a| re.is_match(a.value()))
            .unwrap_or(false)
    });
    if matches {
        out.push(extract(el));
    }
    for child in el.children() {
        if let Some(c) = child.element() {
            collect_regex(c, re, out);
        }
    }
}

/// A device-bound XPath query (`DeviceXPathSelector`).
#[derive(Clone)]
pub struct XPathSelector {
    device: Device,
    raw: String,
}

impl XPathSelector {
    fn new(device: Device, raw: impl Into<String>) -> Self {
        Self {
            device,
            raw: raw.into(),
        }
    }

    pub(crate) fn device(&self) -> &Device {
        &self.device
    }

    pub(crate) fn raw(&self) -> &str {
        &self.raw
    }

    async fn page(&self) -> Result<PageSource> {
        let max_depth = self.device.settings().max_depth;
        let xml = self.device.dump_hierarchy(false, max_depth).await?;
        PageSource::parse(&xml)
    }

    /// All matching elements right now (`all`).
    pub async fn all(&self) -> Result<Vec<XmlElement>> {
        let query = compile_xpath(&self.raw)?;
        self.page().await?.eval(&query)
    }

    /// Whether any element matches (`exists`).
    pub async fn exists(&self) -> Result<bool> {
        Ok(!self.all().await?.is_empty())
    }

    /// The first match, or `None` (`get_last_match`/first).
    pub async fn get(&self) -> Result<Option<XmlElement>> {
        Ok(self.all().await?.into_iter().next())
    }

    /// Poll until an element matches or `timeout` elapses (`wait`).
    pub async fn wait(&self, timeout: f64) -> Result<Option<XmlElement>> {
        let query = compile_xpath(&self.raw)?;
        let deadline = Instant::now() + Duration::from_secs_f64(timeout);
        loop {
            if let Some(el) = self.page().await?.eval(&query)?.into_iter().next() {
                return Ok(Some(el));
            }
            if Instant::now() >= deadline {
                return Ok(None);
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    /// Poll until nothing matches or `timeout` elapses (`wait_gone`).
    pub async fn wait_gone(&self, timeout: f64) -> Result<bool> {
        let query = compile_xpath(&self.raw)?;
        let deadline = Instant::now() + Duration::from_secs_f64(timeout);
        loop {
            if self.page().await?.eval(&query)?.is_empty() {
                return Ok(true);
            }
            if Instant::now() >= deadline {
                return Ok(false);
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    /// Wait for the element, then tap its center (`click`).
    pub async fn click(&self, timeout: f64) -> Result<()> {
        let el = self
            .wait(timeout)
            .await?
            .ok_or_else(|| Error::XPathElementNotFound(self.raw.clone()))?;
        let (x, y) = el
            .center()
            .ok_or_else(|| Error::XPathElementNotFound("element has no bounds".into()))?;
        self.device.click(x as f64, y as f64).await
    }

    /// The matched element's text (`text`).
    pub async fn get_text(&self) -> Result<String> {
        let el = self
            .get()
            .await?
            .ok_or_else(|| Error::XPathElementNotFound(self.raw.clone()))?;
        Ok(el.text().to_string())
    }

    /// Wait for the matched element, then swipe inside its bounds (`el.swipe`).
    /// `scale` is the fraction of the element box covered (e.g. `0.8`).
    pub async fn swipe(
        &self,
        direction: crate::proto::Direction,
        scale: f64,
        timeout: f64,
    ) -> Result<()> {
        let el = self
            .wait(timeout)
            .await?
            .ok_or_else(|| Error::XPathElementNotFound(self.raw.clone()))?;
        let bounds = el
            .bounds()
            .ok_or_else(|| Error::XPathElementNotFound("element has no bounds".into()))?;
        let (from, to) = crate::swipe::swipe_box_coords(direction, scale, bounds);
        self.device
            .swipe(from.0 as f64, from.1 as f64, to.0 as f64, to.1 as f64, None)
            .await
    }

    /// Swipe inside the matched element and return whether the hierarchy changed
    /// (`el.scroll`).
    pub async fn scroll(&self, direction: crate::proto::Direction, timeout: f64) -> Result<bool> {
        let max_depth = self.device.settings().max_depth;
        let before = self.device.dump_hierarchy(false, max_depth).await?;
        self.swipe(direction, 0.8, timeout).await?;
        let after = self.device.dump_hierarchy(false, max_depth).await?;
        Ok(before != after)
    }
}

impl Device {
    /// XPath query entry point (`d.xpath(...)`).
    pub fn xpath(&self, xpath: impl Into<String>) -> XPathSelector {
        XPathSelector::new(self.clone(), xpath)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = r#"<?xml version='1.0' encoding='UTF-8'?>
<hierarchy rotation="0">
  <node class="android.widget.FrameLayout" bounds="[0,0][1080,1920]">
    <node class="android.widget.Button" text="Save" resource-id="com.x:id/save" bounds="[10,20][100,80]"/>
    <node class="android.widget.TextView" text="Hello World" content-desc="greeting" bounds="[0,100][200,140]"/>
  </node>
</hierarchy>"#;

    fn find(xpath: &str) -> Vec<XmlElement> {
        let q = compile_xpath(xpath).unwrap();
        PageSource::parse(XML).unwrap().eval(&q).unwrap()
    }

    #[test]
    fn class_tag_rewrite_and_wildcard() {
        // `//android.widget.Button` resolves because class became the tag.
        let els = find("//android.widget.Button");
        assert_eq!(els.len(), 1);
        assert_eq!(els[0].text(), "Save");
    }

    #[test]
    fn resource_id_shorthand() {
        let els = find("@com.x:id/save");
        assert_eq!(els.len(), 1);
        assert_eq!(els[0].text(), "Save");
    }

    #[test]
    fn plain_text_match() {
        let els = find("Save");
        assert_eq!(els.len(), 1);
    }

    #[test]
    fn contains_match() {
        let els = find("%Hello%");
        assert_eq!(els.len(), 1);
        assert_eq!(els[0].text(), "Hello World");
    }

    #[test]
    fn regex_match_postfilter() {
        let els = find("^Hello.*");
        assert_eq!(els.len(), 1);
        assert_eq!(els[0].text(), "Hello World");
    }

    #[test]
    fn bounds_and_center() {
        let els = find("//android.widget.Button");
        assert_eq!(els[0].bounds(), Some((10, 20, 100, 80)));
        assert_eq!(els[0].center(), Some((55, 50)));
        assert_eq!(els[0].center_offset(None), Some((55, 50)));
        assert_eq!(els[0].center_offset(Some((0.0, 0.0))), Some((10, 20)));
        assert_eq!(els[0].center_offset(Some((1.0, 1.0))), Some((100, 80)));
    }

    #[test]
    fn bounds_preserve_negative_coords_and_offset_truncates() {
        let src = PageSource::parse(
            r#"<display><window bounds="[-20,-10][100,50]"/><node class="TextView" bounds="[11,23][112,74]"/></display>"#,
        )
        .unwrap();
        let win = src.query("//window").unwrap();
        assert_eq!(win[0].bounds(), Some((-20, -10, 100, 50)));
        assert_eq!(win[0].center(), Some((40, 20)));

        let tv = src.query("//TextView").unwrap();
        assert_eq!(tv[0].center(), Some((61, 48)));
        assert_eq!(tv[0].offset(0.5, 0.25), Some((61, 35)));
        assert_eq!(tv[0].center_offset(Some((0.5, 0.25))), Some((61, 35)));
    }

    #[test]
    fn camel_case() {
        assert_eq!(convert_to_camel_case("content-desc"), "contentDesc");
    }
}
