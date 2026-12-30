use jvm_class_proto::{java_class, java_methods};

// interface javax.microedition.io.SocketConnection
#[java_class(name = "javax/microedition/io/SocketConnection", implements("javax/microedition/io/StreamConnection"), public, interface, abstract)]
pub struct SocketConnection;

#[java_methods]
impl SocketConnection {}
