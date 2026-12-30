use jvm::{Array, ClassInstanceRef, Jvm, Result, runtime::JavaLangString};
use jvm_class_proto::{java_class, java_methods};
use rustjava_runtime::classes::java::{
    io::{DataInputStream, DataOutputStream, InputStream, OutputStream},
    lang::String,
};

use wie_jvm_support::WieJvmContext;

#[java_class(name = "net/wie/MidpVirtualInputStream", extends = "java/io/InputStream", public)]
pub struct MidpVirtualInputStream {
    #[field(private)]
    fd: i32,
}

#[java_methods]
impl MidpVirtualInputStream {
    #[method(constructor, public)]
    async fn init(jvm: &Jvm, _: &mut WieJvmContext, mut this: ClassInstanceRef<Self>, fd: i32) -> Result<()> {
        let _: () = jvm.invoke_special(&this, "java/io/InputStream", "<init>", "()V", ()).await?;
        jvm.put_field(&mut this, "net/wie/MidpVirtualInputStream", "fd", "I", fd).await
    }

    #[method(public)]
    async fn available(jvm: &Jvm, context: &mut WieJvmContext, this: ClassInstanceRef<Self>) -> Result<i32> {
        let fd: i32 = jvm.get_field(&this, "net/wie/MidpVirtualInputStream", "fd", "I").await?;
        Ok(context.system().virtual_net().rx_len(fd) as i32)
    }

    #[method(name = "read", public)]
    async fn read_byte(jvm: &Jvm, context: &mut WieJvmContext, this: ClassInstanceRef<Self>) -> Result<i32> {
        let fd: i32 = jvm.get_field(&this, "net/wie/MidpVirtualInputStream", "fd", "I").await?;
        let bytes = context.system().virtual_net().read_socket(fd, 1);
        Ok(bytes.first().map_or(-1, |&b| b as i32))
    }

    #[method(name = "read", public)]
    async fn read_array_full(jvm: &Jvm, context: &mut WieJvmContext, this: ClassInstanceRef<Self>, buf: ClassInstanceRef<Array<i8>>) -> Result<i32> {
        if buf.is_null() {
            return Err(jvm.exception("java/lang/NullPointerException", "buf is null").await);
        }
        let len = jvm.array_length(&buf).await? as i32;
        Self::read_array(jvm, context, this, buf, 0, len).await
    }

    #[method(name = "read", public)]
    async fn read_array(
        jvm: &Jvm,
        context: &mut WieJvmContext,
        this: ClassInstanceRef<Self>,
        mut buf: ClassInstanceRef<Array<i8>>,
        offset: i32,
        length: i32,
    ) -> Result<i32> {
        if buf.is_null() {
            return Err(jvm.exception("java/lang/NullPointerException", "buf is null").await);
        }
        let buf_len = jvm.array_length(&buf).await? as i32;
        if offset < 0 || length < 0 || offset + length > buf_len {
            return Err(jvm.exception("java/lang/IndexOutOfBoundsException", "invalid range").await);
        }
        if length == 0 {
            return Ok(0);
        }
        let fd: i32 = jvm.get_field(&this, "net/wie/MidpVirtualInputStream", "fd", "I").await?;
        let bytes = context.system().virtual_net().read_socket(fd, length as usize);
        if bytes.is_empty() {
            return Ok(-1);
        }
        let signed: alloc::vec::Vec<i8> = bytes.iter().map(|&b| b as i8).collect();
        jvm.store_array(&mut buf, offset as usize, signed).await?;
        Ok(bytes.len() as i32)
    }

    #[method(public)]
    async fn close(_jvm: &Jvm, _: &mut WieJvmContext, _this: ClassInstanceRef<Self>) -> Result<()> {
        Ok(())
    }
}

#[java_class(name = "net/wie/MidpVirtualOutputStream", extends = "java/io/OutputStream", public)]
pub struct MidpVirtualOutputStream {
    #[field(private)]
    fd: i32,
}

#[java_methods]
impl MidpVirtualOutputStream {
    #[method(constructor, public)]
    async fn init(jvm: &Jvm, _: &mut WieJvmContext, mut this: ClassInstanceRef<Self>, fd: i32) -> Result<()> {
        let _: () = jvm.invoke_special(&this, "java/io/OutputStream", "<init>", "()V", ()).await?;
        jvm.put_field(&mut this, "net/wie/MidpVirtualOutputStream", "fd", "I", fd).await
    }

    #[method(name = "write", public)]
    async fn write_byte(jvm: &Jvm, context: &mut WieJvmContext, this: ClassInstanceRef<Self>, byte: i32) -> Result<()> {
        let fd: i32 = jvm.get_field(&this, "net/wie/MidpVirtualOutputStream", "fd", "I").await?;
        let _ = context.system().virtual_net().write_socket(fd, &[byte as u8]);
        Ok(())
    }

    #[method(name = "write", public)]
    async fn write_array_full(jvm: &Jvm, context: &mut WieJvmContext, this: ClassInstanceRef<Self>, buf: ClassInstanceRef<Array<i8>>) -> Result<()> {
        if buf.is_null() {
            return Err(jvm.exception("java/lang/NullPointerException", "buf is null").await);
        }
        let len = jvm.array_length(&buf).await? as i32;
        Self::write_array(jvm, context, this, buf, 0, len).await
    }

    #[method(name = "write", public)]
    async fn write_array(
        jvm: &Jvm,
        context: &mut WieJvmContext,
        this: ClassInstanceRef<Self>,
        buf: ClassInstanceRef<Array<i8>>,
        offset: i32,
        length: i32,
    ) -> Result<()> {
        if buf.is_null() {
            return Err(jvm.exception("java/lang/NullPointerException", "buf is null").await);
        }
        let buf_len = jvm.array_length(&buf).await? as i32;
        if offset < 0 || length < 0 || offset + length > buf_len {
            return Err(jvm.exception("java/lang/IndexOutOfBoundsException", "invalid range").await);
        }
        if length == 0 {
            return Ok(());
        }
        let fd: i32 = jvm.get_field(&this, "net/wie/MidpVirtualOutputStream", "fd", "I").await?;
        let raw = jvm.load_array::<i8>(&buf, offset as usize, length as usize).await?;
        let bytes: alloc::vec::Vec<u8> = raw.into_iter().map(|b| b as u8).collect();
        let _ = context.system().virtual_net().write_socket(fd, &bytes);
        Ok(())
    }

    #[method(public)]
    async fn flush(_jvm: &Jvm, _: &mut WieJvmContext, _this: ClassInstanceRef<Self>) -> Result<()> {
        Ok(())
    }

    #[method(public)]
    async fn close(_jvm: &Jvm, _: &mut WieJvmContext, _this: ClassInstanceRef<Self>) -> Result<()> {
        Ok(())
    }
}

#[java_class(name = "net/wie/MidpVirtualHttpConnection", implements("javax/microedition/io/HttpConnection", "javax/microedition/io/SocketConnection"), public)]
pub struct MidpVirtualHttpConnection {
    #[field(private)]
    url: ClassInstanceRef<String>,
    #[field(private)]
    method: ClassInstanceRef<String>,
    #[field(private)]
    fd: i32,
}

#[java_methods]
impl MidpVirtualHttpConnection {
    #[method(constructor, public)]
    async fn init(jvm: &Jvm, context: &mut WieJvmContext, mut this: ClassInstanceRef<Self>, url: ClassInstanceRef<String>) -> Result<()> {
        let _: () = jvm.invoke_special(&this, "java/lang/Object", "<init>", "()V", ()).await?;
        let url_str = JavaLangString::to_rust_string(jvm, &url).await?;
        let fd = context.system().virtual_net().open_socket();
        context.system().virtual_net().connect_socket(fd, &url_str);
        let get = JavaLangString::from_rust_string(jvm, "GET").await?;
        jvm.put_field(&mut this, "net/wie/MidpVirtualHttpConnection", "url", "Ljava/lang/String;", url)
            .await?;
        jvm.put_field(&mut this, "net/wie/MidpVirtualHttpConnection", "method", "Ljava/lang/String;", get)
            .await?;
        jvm.put_field(&mut this, "net/wie/MidpVirtualHttpConnection", "fd", "I", fd).await
    }

    #[method(public)]
    async fn close(jvm: &Jvm, context: &mut WieJvmContext, this: ClassInstanceRef<Self>) -> Result<()> {
        let fd: i32 = jvm.get_field(&this, "net/wie/MidpVirtualHttpConnection", "fd", "I").await?;
        context.system().virtual_net().close_socket(fd);
        Ok(())
    }

    #[method(public)]
    async fn open_input_stream(jvm: &Jvm, context: &mut WieJvmContext, this: ClassInstanceRef<Self>) -> Result<ClassInstanceRef<InputStream>> {
        let fd: i32 = jvm.get_field(&this, "net/wie/MidpVirtualHttpConnection", "fd", "I").await?;
        context.system().virtual_net().ensure_http_response(fd);
        Ok(jvm.new_class("net/wie/MidpVirtualInputStream", "(I)V", (fd,)).await?.into())
    }

    #[method(public)]
    async fn open_data_input_stream(jvm: &Jvm, context: &mut WieJvmContext, this: ClassInstanceRef<Self>) -> Result<ClassInstanceRef<DataInputStream>> {
        let is = Self::open_input_stream(jvm, context, this).await?;
        Ok(jvm.new_class("java/io/DataInputStream", "(Ljava/io/InputStream;)V", (is,)).await?.into())
    }

    #[method(public)]
    async fn open_output_stream(jvm: &Jvm, _context: &mut WieJvmContext, this: ClassInstanceRef<Self>) -> Result<ClassInstanceRef<OutputStream>> {
        let fd: i32 = jvm.get_field(&this, "net/wie/MidpVirtualHttpConnection", "fd", "I").await?;
        Ok(jvm.new_class("net/wie/MidpVirtualOutputStream", "(I)V", (fd,)).await?.into())
    }

    #[method(public)]
    async fn open_data_output_stream(
        jvm: &Jvm,
        context: &mut WieJvmContext,
        this: ClassInstanceRef<Self>,
    ) -> Result<ClassInstanceRef<DataOutputStream>> {
        let os = Self::open_output_stream(jvm, context, this).await?;
        Ok(jvm.new_class("java/io/DataOutputStream", "(Ljava/io/OutputStream;)V", (os,)).await?.into())
    }

    #[method(public)]
    async fn get_type(jvm: &Jvm, _: &mut WieJvmContext, _this: ClassInstanceRef<Self>) -> Result<ClassInstanceRef<String>> {
        Ok(JavaLangString::from_rust_string(jvm, "text/plain").await?.into())
    }

    #[method(public)]
    async fn get_encoding(jvm: &Jvm, _: &mut WieJvmContext, _this: ClassInstanceRef<Self>) -> Result<ClassInstanceRef<String>> {
        Ok(JavaLangString::from_rust_string(jvm, "utf-8").await?.into())
    }

    #[method(public)]
    async fn get_length(jvm: &Jvm, context: &mut WieJvmContext, this: ClassInstanceRef<Self>) -> Result<i64> {
        let fd: i32 = jvm.get_field(&this, "net/wie/MidpVirtualHttpConnection", "fd", "I").await?;
        context.system().virtual_net().ensure_http_response(fd);
        Ok(context.system().virtual_net().rx_len(fd) as i64)
    }

    #[method(name = "getURL", public)]
    async fn get_url(jvm: &Jvm, _: &mut WieJvmContext, this: ClassInstanceRef<Self>) -> Result<ClassInstanceRef<String>> {
        jvm.get_field(&this, "net/wie/MidpVirtualHttpConnection", "url", "Ljava/lang/String;").await
    }

    #[method(public)]
    async fn get_protocol(jvm: &Jvm, _: &mut WieJvmContext, _this: ClassInstanceRef<Self>) -> Result<ClassInstanceRef<String>> {
        Ok(JavaLangString::from_rust_string(jvm, "http").await?.into())
    }

    #[method(public)]
    async fn get_host(jvm: &Jvm, _: &mut WieJvmContext, _this: ClassInstanceRef<Self>) -> Result<ClassInstanceRef<String>> {
        Ok(JavaLangString::from_rust_string(jvm, "localhost").await?.into())
    }

    #[method(public)]
    async fn get_file(jvm: &Jvm, _: &mut WieJvmContext, _this: ClassInstanceRef<Self>) -> Result<ClassInstanceRef<String>> {
        Ok(JavaLangString::from_rust_string(jvm, "/").await?.into())
    }

    #[method(public)]
    async fn get_ref(_jvm: &Jvm, _: &mut WieJvmContext, _this: ClassInstanceRef<Self>) -> Result<ClassInstanceRef<String>> {
        Ok(None.into())
    }

    #[method(public)]
    async fn get_query(_jvm: &Jvm, _: &mut WieJvmContext, _this: ClassInstanceRef<Self>) -> Result<ClassInstanceRef<String>> {
        Ok(None.into())
    }

    #[method(public)]
    async fn get_port(_jvm: &Jvm, _: &mut WieJvmContext, _this: ClassInstanceRef<Self>) -> Result<i32> {
        Ok(80)
    }

    #[method(public)]
    async fn get_request_method(jvm: &Jvm, _: &mut WieJvmContext, this: ClassInstanceRef<Self>) -> Result<ClassInstanceRef<String>> {
        jvm.get_field(&this, "net/wie/MidpVirtualHttpConnection", "method", "Ljava/lang/String;")
            .await
    }

    #[method(public)]
    async fn set_request_method(
        jvm: &Jvm,
        _: &mut WieJvmContext,
        mut this: ClassInstanceRef<Self>,
        method: ClassInstanceRef<String>,
    ) -> Result<()> {
        jvm.put_field(&mut this, "net/wie/MidpVirtualHttpConnection", "method", "Ljava/lang/String;", method)
            .await
    }

    #[method(public)]
    async fn get_request_property(
        _jvm: &Jvm,
        _: &mut WieJvmContext,
        _this: ClassInstanceRef<Self>,
        _key: ClassInstanceRef<String>,
    ) -> Result<ClassInstanceRef<String>> {
        Ok(None.into())
    }

    #[method(public)]
    async fn set_request_property(
        _jvm: &Jvm,
        _: &mut WieJvmContext,
        _this: ClassInstanceRef<Self>,
        _key: ClassInstanceRef<String>,
        _value: ClassInstanceRef<String>,
    ) -> Result<()> {
        Ok(())
    }

    #[method(public)]
    async fn get_response_code(jvm: &Jvm, context: &mut WieJvmContext, this: ClassInstanceRef<Self>) -> Result<i32> {
        let fd: i32 = jvm.get_field(&this, "net/wie/MidpVirtualHttpConnection", "fd", "I").await?;
        context.system().virtual_net().ensure_http_response(fd);
        Ok(200)
    }

    #[method(public)]
    async fn get_response_message(jvm: &Jvm, _: &mut WieJvmContext, _this: ClassInstanceRef<Self>) -> Result<ClassInstanceRef<String>> {
        Ok(JavaLangString::from_rust_string(jvm, "OK").await?.into())
    }

    #[method(public)]
    async fn get_expiration(_jvm: &Jvm, _: &mut WieJvmContext, _this: ClassInstanceRef<Self>) -> Result<i64> {
        Ok(0)
    }

    #[method(public)]
    async fn get_date(_jvm: &Jvm, _: &mut WieJvmContext, _this: ClassInstanceRef<Self>) -> Result<i64> {
        Ok(0)
    }

    #[method(public)]
    async fn get_last_modified(_jvm: &Jvm, _: &mut WieJvmContext, _this: ClassInstanceRef<Self>) -> Result<i64> {
        Ok(0)
    }

    #[method(public)]
    async fn get_header_field(
        _jvm: &Jvm,
        _: &mut WieJvmContext,
        _this: ClassInstanceRef<Self>,
        _name: ClassInstanceRef<String>,
    ) -> Result<ClassInstanceRef<String>> {
        Ok(None.into())
    }

    #[method(public)]
    async fn get_header_field_int(
        _jvm: &Jvm,
        _: &mut WieJvmContext,
        _this: ClassInstanceRef<Self>,
        _name: ClassInstanceRef<String>,
        default: i32,
    ) -> Result<i32> {
        Ok(default)
    }

    #[method(public)]
    async fn get_header_field_date(
        _jvm: &Jvm,
        _: &mut WieJvmContext,
        _this: ClassInstanceRef<Self>,
        _name: ClassInstanceRef<String>,
        default: i64,
    ) -> Result<i64> {
        Ok(default)
    }

    #[method(name = "getHeaderField", public)]
    async fn get_header_field_by_index(
        _jvm: &Jvm,
        _: &mut WieJvmContext,
        _this: ClassInstanceRef<Self>,
        _index: i32,
    ) -> Result<ClassInstanceRef<String>> {
        Ok(None.into())
    }

    #[method(public)]
    async fn get_header_field_key(
        _jvm: &Jvm,
        _: &mut WieJvmContext,
        _this: ClassInstanceRef<Self>,
        _index: i32,
    ) -> Result<ClassInstanceRef<String>> {
        Ok(None.into())
    }
}
