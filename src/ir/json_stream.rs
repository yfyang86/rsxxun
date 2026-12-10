//! JSON written as it is produced, for what is not held whole.
//!
//! `serde_json::to_vec_pretty` needs the whole value first. A workbook of
//! a million rows has its cells one batch at a time, so here the writer
//! opens and closes the structure itself and takes each value as it
//! comes. The layout is fixed: a field or an element to a line, every
//! value compact on its line, as `serde_json` writes it. A file written
//! this way reads back into the same types as a pretty-printed one.

use std::io::{self, Write};

use serde::Serialize;

/// Writes JSON to `out`.
pub struct Json<W: Write> {
    out: W,
    /// Whether nothing was written yet in the object or array being
    /// written, innermost last.
    fresh: Vec<bool>,
    /// A field's name was just written: what follows is its value, and
    /// goes on the same line.
    after_name: bool,
}

impl<W: Write> Json<W> {
    pub fn new(out: W) -> Json<W> {
        Json { out, fresh: Vec::new(), after_name: false }
    }

    fn indent(&mut self) -> io::Result<()> {
        self.out.write_all(b"\n")?;
        for _ in 0..self.fresh.len() {
            self.out.write_all(b"  ")?;
        }
        Ok(())
    }

    /// What comes before the next element or field of the level being
    /// written.
    fn separate(&mut self) -> io::Result<()> {
        match self.fresh.last_mut() {
            Some(fresh) => {
                if *fresh {
                    *fresh = false;
                } else {
                    self.out.write_all(b",")?;
                }
                self.indent()
            }
            None => Ok(()),
        }
    }

    pub fn begin_object(&mut self) -> io::Result<()> {
        self.before_value()?;
        self.out.write_all(b"{")?;
        self.fresh.push(true);
        Ok(())
    }

    pub fn end_object(&mut self) -> io::Result<()> {
        let fresh = self.fresh.pop().expect("an object was begun");
        if !fresh {
            self.indent()?;
        }
        self.out.write_all(b"}")
    }

    pub fn begin_array(&mut self) -> io::Result<()> {
        self.before_value()?;
        self.out.write_all(b"[")?;
        self.fresh.push(true);
        Ok(())
    }

    /// An object or an array that opens as the value of a field goes on
    /// the field's line; as an element of an array, on a line of its own.
    fn before_value(&mut self) -> io::Result<()> {
        if self.after_name {
            self.after_name = false;
            Ok(())
        } else {
            self.separate()
        }
    }

    pub fn end_array(&mut self) -> io::Result<()> {
        let fresh = self.fresh.pop().expect("an array was begun");
        if !fresh {
            self.indent()?;
        }
        self.out.write_all(b"]")
    }

    /// The name of a field; what follows is its value.
    fn name(&mut self, name: &str) -> io::Result<()> {
        self.separate()?;
        serde_json::to_writer(&mut self.out, name)?;
        self.out.write_all(b": ")?;
        self.after_name = true;
        Ok(())
    }

    /// `"name": value`, the value compact on the line.
    pub fn field(&mut self, name: &str, value: &(impl Serialize + ?Sized)) -> io::Result<()> {
        self.name(name)?;
        self.after_name = false;
        serde_json::to_writer(&mut self.out, value).map_err(io::Error::other)
    }

    /// `"name":` followed by an object the caller opens and closes.
    pub fn object_field(&mut self, name: &str) -> io::Result<()> {
        self.name(name)?;
        self.begin_object()
    }

    /// `"name":` followed by an array the caller opens and closes.
    pub fn array_field(&mut self, name: &str) -> io::Result<()> {
        self.name(name)?;
        self.begin_array()
    }

    /// An element that is JSON already, on one line of its own.
    pub fn element(&mut self, json: &str) -> io::Result<()> {
        self.separate()?;
        self.out.write_all(json.as_bytes())
    }

    /// Closes what was written and hands the writer back.
    pub fn finish(self) -> W {
        self.out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn written(build: impl FnOnce(&mut Json<Vec<u8>>)) -> String {
        let mut json = Json::new(Vec::new());
        build(&mut json);
        String::from_utf8(json.finish()).unwrap()
    }

    #[test]
    fn a_field_or_an_element_to_a_line_and_every_value_compact() {
        let text = written(|json| {
            json.begin_object().unwrap();
            json.field("name", &"book.xlsx").unwrap();
            json.object_field("source").unwrap();
            json.field("engine", &"gridcraft").unwrap();
            json.end_object().unwrap();
            json.array_field("sheets").unwrap();
            json.begin_object().unwrap();
            json.field("id", &"s1").unwrap();
            json.array_field("cells").unwrap();
            json.element("[0, 0, {\"shown\": \"Item\"}]").unwrap();
            json.element("[0, 1, {\"shown\": \"3\"}]").unwrap();
            json.end_array().unwrap();
            json.end_object().unwrap();
            json.end_array().unwrap();
            json.array_field("losses").unwrap();
            json.end_array().unwrap();
            json.object_field("styles").unwrap();
            json.end_object().unwrap();
            json.end_object().unwrap();
        });
        assert_eq!(
            text,
            "{\n  \"name\": \"book.xlsx\",\n  \"source\": {\n    \"engine\": \"gridcraft\"\n  },\n  \"sheets\": [\n    {\n      \"id\": \"s1\",\n      \"cells\": [\n        [0, 0, {\"shown\": \"Item\"}],\n        [0, 1, {\"shown\": \"3\"}]\n      ]\n    }\n  ],\n  \"losses\": [],\n  \"styles\": {}\n}"
        );
        // It is the JSON serde would have written, field for field.
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value["sheets"][0]["cells"][1][2]["shown"], "3");
    }

    #[test]
    fn a_value_that_cannot_be_json_is_an_error_not_a_panic() {
        struct Refused;
        impl Serialize for Refused {
            fn serialize<S: serde::Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
                Err(serde::ser::Error::custom("refused"))
            }
        }
        let mut json = Json::new(Vec::new());
        json.begin_object().unwrap();
        assert!(json.field("bad", &Refused).is_err());
        json.field("fine", &7).unwrap();
        assert!(json.end_object().is_ok());
    }

    #[test]
    fn elements_of_an_array_are_separated_by_commas_only() {
        let text = written(|json| {
            json.begin_array().unwrap();
            json.element("1").unwrap();
            json.element("2").unwrap();
            json.end_array().unwrap();
        });
        assert_eq!(text, "[\n  1,\n  2\n]");
    }
}
