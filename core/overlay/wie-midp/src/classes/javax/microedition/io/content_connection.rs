use jvm_class_proto::{java_class, java_methods};

// interface javax.microedition.io.ContentConnection
#[java_class(name = "javax/microedition/io/ContentConnection", implements("javax/microedition/io/StreamConnection"), public, interface, abstract)]
pub struct ContentConnection;

#[java_methods]
impl ContentConnection {}
