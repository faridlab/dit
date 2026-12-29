# A request on Linux is no longer lost to an interruption

A Morse run or `dit upgrade` could fail with `Interrupted system call` on Linux when the system
interrupted the wait for an answer, although the server had done nothing wrong. DIT now goes on
waiting until the answer comes or the time limit is reached.
