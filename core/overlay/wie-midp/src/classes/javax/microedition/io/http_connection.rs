use jvm_class_proto::{java_class, java_methods};

// interface javax.microedition.io.HttpConnection
#[java_class(name = "javax/microedition/io/HttpConnection", implements("javax/microedition/io/ContentConnection"), public, interface, abstract)]
pub struct HttpConnection;

#[java_methods]
impl HttpConnection {}
