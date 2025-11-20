use std::{
    io::{self, Read},
    process,
    time::{Duration, Instant},
};

/// An error that can occur while running a command and reading its output.
///
/// This error can be seamlessly converted to an `io::Error` via a `From`
/// implementation.
#[derive(Debug)]
pub struct CommandError {
    kind: CommandErrorKind,
}

#[derive(Debug)]
enum CommandErrorKind {
    Io(io::Error),
    Stderr(Vec<u8>),
    Timeout,
    OutputTooLarge,
}

impl CommandError {
    /// Create an error from an I/O error.
    pub(crate) fn io(ioerr: io::Error) -> CommandError {
        CommandError { kind: CommandErrorKind::Io(ioerr) }
    }

    /// Create an error from the contents of stderr (which may be empty).
    pub(crate) fn stderr(bytes: Vec<u8>) -> CommandError {
        CommandError { kind: CommandErrorKind::Stderr(bytes) }
    }

    /// Create a timeout error.
    pub(crate) fn timeout() -> CommandError {
        CommandError { kind: CommandErrorKind::Timeout }
    }

    /// Create an output too large error.
    pub(crate) fn output_too_large() -> CommandError {
        CommandError { kind: CommandErrorKind::OutputTooLarge }
    }

    /// Returns true if and only if this error has empty data from stderr.
    pub(crate) fn is_empty(&self) -> bool {
        match self.kind {
            CommandErrorKind::Stderr(ref bytes) => bytes.is_empty(),
            _ => false,
        }
    }
}

impl std::error::Error for CommandError {}

impl std::fmt::Display for CommandError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.kind {
            CommandErrorKind::Io(ref e) => e.fmt(f),
            CommandErrorKind::Stderr(ref bytes) => {
                let msg = String::from_utf8_lossy(bytes);
                if msg.trim().is_empty() {
                    write!(f, "<stderr is empty>")
                } else {
                    let div = "-".repeat(79);
                    write!(
                        f,
                        "\n{div}\n{msg}\n{div}",
                        div = div,
                        msg = msg.trim()
                    )
                }
            }
            CommandErrorKind::Timeout => {
                write!(f, "command timed out")
            }
            CommandErrorKind::OutputTooLarge => {
                write!(f, "command output too large")
            }
        }
    }
}

impl From<io::Error> for CommandError {
    fn from(ioerr: io::Error) -> CommandError {
        CommandError { kind: CommandErrorKind::Io(ioerr) }
    }
}

impl From<CommandError> for io::Error {
    fn from(cmderr: CommandError) -> io::Error {
        match cmderr.kind {
            CommandErrorKind::Io(ioerr) => ioerr,
            CommandErrorKind::Stderr(_) => {
                io::Error::new(io::ErrorKind::Other, cmderr)
            }
            CommandErrorKind::Timeout => {
                io::Error::new(io::ErrorKind::TimedOut, cmderr)
            }
            CommandErrorKind::OutputTooLarge => {
                io::Error::new(io::ErrorKind::Other, cmderr)
            }
        }
    }
}

/// Configures and builds a streaming reader for process output.
#[derive(Clone, Debug)]
pub struct CommandReaderBuilder {
    async_stderr: bool,
    timeout: Option<Duration>,
    max_stderr_bytes: Option<usize>,
    max_stdout_bytes: Option<usize>,
}

impl Default for CommandReaderBuilder {
    fn default() -> Self {
        CommandReaderBuilder {
            async_stderr: true,
            timeout: Some(Duration::from_secs(30)), // Default 30 second timeout
            max_stderr_bytes: Some(1024 * 1024), // Default 1MB stderr limit
            max_stdout_bytes: Some(100 * 1024 * 1024), // Default 100MB stdout limit
        }
    }
}

impl CommandReaderBuilder {
    /// Create a new builder with the default configuration.
    pub fn new() -> CommandReaderBuilder {
        CommandReaderBuilder::default()
    }

    /// Build a new streaming reader for the given command's output.
    ///
    /// The caller should set everything that's required on the given command
    /// before building a reader, such as its arguments, environment and
    /// current working directory. Settings such as the stdout and stderr (but
    /// not stdin) pipes will be overridden so that they can be controlled by
    /// the reader.
    ///
    /// If there was a problem spawning the given command, then its error is
    /// returned.
    pub fn build(
        &self,
        command: &mut process::Command,
    ) -> Result<CommandReader, CommandError> {
        let mut child = command
            .stdout(process::Stdio::piped())
            .stderr(process::Stdio::piped())
            .spawn()?;
        let stderr = if self.async_stderr {
            StderrReader::r#async(child.stderr.take().unwrap(), self.max_stderr_bytes)
        } else {
            StderrReader::sync(child.stderr.take().unwrap())
        };
        Ok(CommandReader { 
            child, 
            stderr, 
            eof: false,
            start_time: Instant::now(),
            timeout: self.timeout,
            max_stdout_bytes: self.max_stdout_bytes,
            bytes_read: 0,
        })
    }

    /// When enabled, the reader will asynchronously read the contents of the
    /// command's stderr output. When disabled, stderr is only read after the
    /// stdout stream has been exhausted (or if the process quits with an error
    /// code).
    ///
    /// Note that when enabled, this may require launching an additional
    /// thread in order to read stderr. This is done so that the process being
    /// executed is never blocked from writing to stdout or stderr. If this is
    /// disabled, then it is possible for the process to fill up the stderr
    /// buffer and deadlock.
    ///
    /// This is enabled by default.
    pub fn async_stderr(&mut self, yes: bool) -> &mut CommandReaderBuilder {
        self.async_stderr = yes;
        self
    }

    /// Set the timeout for command execution.
    /// 
    /// If set to None, no timeout will be enforced. If set to Some(duration),
    /// the command will be terminated if it runs longer than the specified duration.
    pub fn timeout(&mut self, timeout: Option<Duration>) -> &mut CommandReaderBuilder {
        self.timeout = timeout;
        self
    }

    /// Set the maximum number of bytes to read from stderr.
    /// 
    /// If set to None, no limit will be enforced. If set to Some(bytes),
    /// stderr reading will be terminated if it exceeds the specified limit.
    pub fn max_stderr_bytes(&mut self, max_bytes: Option<usize>) -> &mut CommandReaderBuilder {
        self.max_stderr_bytes = max_bytes;
        self
    }

    /// Set the maximum number of bytes to read from stdout.
    /// 
    /// If set to None, no limit will be enforced. If set to Some(bytes),
    /// stdout reading will be terminated if it exceeds the specified limit.
    pub fn max_stdout_bytes(&mut self, max_bytes: Option<usize>) -> &mut CommandReaderBuilder {
        self.max_stdout_bytes = max_bytes;
        self
    }
}

/// A streaming reader for a command's output.
///
/// The purpose of this reader is to provide an easy way to execute processes
/// whose stdout is read in a streaming way while also making the processes'
/// stderr available when the process fails with an exit code. This makes it
/// possible to execute processes while surfacing the underlying failure mode
/// in the case of an error.
///
/// Moreover, by default, this reader will asynchronously read the processes'
/// stderr. This prevents subtle deadlocking bugs for noisy processes that
/// write a lot to stderr. Currently, the entire contents of stderr is read
/// on to the heap.
///
/// # Example
///
/// This example shows how to invoke `gzip` to decompress the contents of a
/// file. If the `gzip` command reports a failing exit status, then its stderr
/// is returned as an error.
///
/// ```no_run
/// use std::{io::Read, process::Command};
///
/// use grep_cli::CommandReader;
///
/// let mut cmd = Command::new("gzip");
/// cmd.arg("-d").arg("-c").arg("/usr/share/man/man1/ls.1.gz");
///
/// let mut rdr = CommandReader::new(&mut cmd)?;
/// let mut contents = vec![];
/// rdr.read_to_end(&mut contents)?;
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug)]
pub struct CommandReader {
    child: process::Child,
    stderr: StderrReader,
    /// This is set to true once 'read' returns zero bytes. When this isn't
    /// set and we close the reader, then we anticipate a pipe error when
    /// reaping the child process and silence it.
    eof: bool,
    /// The time when the command was started, used for timeout checking.
    start_time: Instant,
    /// Optional timeout for the command execution.
    timeout: Option<Duration>,
    /// Optional maximum number of bytes to read from stdout.
    max_stdout_bytes: Option<usize>,
    /// Number of bytes read from stdout so far.
    bytes_read: usize,
}

impl CommandReader {
    /// Create a new streaming reader for the given command using the default
    /// configuration.
    ///
    /// The caller should set everything that's required on the given command
    /// before building a reader, such as its arguments, environment and
    /// current working directory. Settings such as the stdout and stderr (but
    /// not stdin) pipes will be overridden so that they can be controlled by
    /// the reader.
    ///
    /// If there was a problem spawning the given command, then its error is
    /// returned.
    ///
    /// If the caller requires additional configuration for the reader
    /// returned, then use [`CommandReaderBuilder`].
    pub fn new(
        cmd: &mut process::Command,
    ) -> Result<CommandReader, CommandError> {
        CommandReaderBuilder::new().build(cmd)
    }

    /// Closes the CommandReader, freeing any resources used by its underlying
    /// child process. If the child process exits with a nonzero exit code, the
    /// returned Err value will include its stderr.
    ///
    /// `close` is idempotent, meaning it can be safely called multiple times.
    /// The first call closes the CommandReader and any subsequent calls do
    /// nothing.
    ///
    /// This method should be called after partially reading a file to prevent
    /// resource leakage. However there is no need to call `close` explicitly
    /// if your code always calls `read` to EOF, as `read` takes care of
    /// calling `close` in this case.
    ///
    /// `close` is also called in `drop` as a last line of defense against
    /// resource leakage. Any error from the child process is then printed as a
    /// warning to stderr. This can be avoided by explicitly calling `close`
    /// before the CommandReader is dropped.
    pub fn close(&mut self) -> io::Result<()> {
        // Dropping stdout closes the underlying file descriptor, which should
        // cause a well-behaved child process to exit. If child.stdout is None
        // we assume that close() has already been called and do nothing.
        let stdout = match self.child.stdout.take() {
            None => return Ok(()),
            Some(stdout) => stdout,
        };
        drop(stdout);
        if self.child.wait()?.success() {
            Ok(())
        } else {
            let err = self.stderr.read_to_end();
            // In the specific case where we haven't consumed the full data
            // from the child process, then closing stdout above results in
            // a pipe signal being thrown in most cases. But I don't think
            // there is any reliable and portable way of detecting it. Instead,
            // if we know we haven't hit EOF (so we anticipate a broken pipe
            // error) and if stderr otherwise doesn't have anything on it, then
            // we assume total success.
            if !self.eof && err.is_empty() {
                return Ok(());
            }
            Err(io::Error::from(err))
        }
    }
}

impl Drop for CommandReader {
    fn drop(&mut self) {
        if let Err(error) = self.close() {
            log::warn!("{}", error);
        }
    }
}

impl io::Read for CommandReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        // Check timeout
        if let Some(timeout) = self.timeout {
            if self.start_time.elapsed() > timeout {
                // Kill the child process
                let _ = self.child.kill();
                return Err(io::Error::from(CommandError::timeout()));
            }
        }

        let stdout = match self.child.stdout {
            None => return Ok(0),
            Some(ref mut stdout) => stdout,
        };

        // Check stdout size limit before reading
        if let Some(max_bytes) = self.max_stdout_bytes {
            if self.bytes_read >= max_bytes {
                // Kill the child process
                let _ = self.child.kill();
                return Err(io::Error::from(CommandError::output_too_large()));
            }
            
            // Limit the read size to not exceed the maximum
            let remaining = max_bytes - self.bytes_read;
            let read_size = std::cmp::min(buf.len(), remaining);
            let limited_buf = &mut buf[..read_size];
            
            let nread = stdout.read(limited_buf)?;
            self.bytes_read += nread;
            
            if nread == 0 {
                self.eof = true;
                self.close().map(|_| 0)
            } else {
                Ok(nread)
            }
        } else {
            let nread = stdout.read(buf)?;
            self.bytes_read += nread;
            
            if nread == 0 {
                self.eof = true;
                self.close().map(|_| 0)
            } else {
                Ok(nread)
            }
        }
    }
}

/// A reader that encapsulates the asynchronous or synchronous reading of
/// stderr.
#[derive(Debug)]
enum StderrReader {
    Async(Option<std::thread::JoinHandle<CommandError>>),
    Sync(process::ChildStderr),
}

impl StderrReader {
    /// Create a reader for stderr that reads contents asynchronously.
    fn r#async(mut stderr: process::ChildStderr, max_bytes: Option<usize>) -> StderrReader {
        let handle =
            std::thread::spawn(move || stderr_to_command_error(&mut stderr, max_bytes));
        StderrReader::Async(Some(handle))
    }

    /// Create a reader for stderr that reads contents synchronously.
    fn sync(stderr: process::ChildStderr) -> StderrReader {
        StderrReader::Sync(stderr)
    }

    /// Consumes all of stderr on to the heap and returns it as an error.
    ///
    /// If there was a problem reading stderr itself, then this returns an I/O
    /// command error.
    fn read_to_end(&mut self) -> CommandError {
        match *self {
            StderrReader::Async(ref mut handle) => {
                let handle = handle
                    .take()
                    .expect("read_to_end cannot be called more than once");
                handle.join().expect("stderr reading thread does not panic")
            }
            StderrReader::Sync(ref mut stderr) => {
                stderr_to_command_error(stderr, None)
            }
        }
    }
}

fn stderr_to_command_error(stderr: &mut process::ChildStderr, max_bytes: Option<usize>) -> CommandError {
    let mut bytes = vec![];
    
    if let Some(max) = max_bytes {
        // Read with size limit using a buffer approach
        let mut buffer = [0; 8192];
        let mut total_read = 0;
        
        loop {
            let remaining = max.saturating_sub(total_read);
            if remaining == 0 {
                return CommandError::output_too_large();
            }
            
            let to_read = std::cmp::min(buffer.len(), remaining);
            match stderr.read(&mut buffer[..to_read]) {
                Ok(0) => break, // EOF
                Ok(n) => {
                    bytes.extend_from_slice(&buffer[..n]);
                    total_read += n;
                }
                Err(err) => return CommandError::io(err),
            }
        }
        CommandError::stderr(bytes)
    } else {
        // Read without limit (original behavior)
        match stderr.read_to_end(&mut bytes) {
            Ok(_) => CommandError::stderr(bytes),
            Err(err) => CommandError::io(err),
        }
    }
}
