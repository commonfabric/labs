"""Supervise evaluation tools independently of the assertions they run."""
from collections import deque
from concurrent.futures import Future, TimeoutError as WorkerTimeout
from contextlib import contextmanager
import os
import signal
import subprocess
from threading import Thread

# The runner reports a stuck child as infrastructure. No assertion,
# protocol step, or individual user gesture uses this limit.
RUNNER_SECONDS = 30 * 60


def stop_group(child):
    # A worker may outlive its session leader and retain a captured pipe.
    # Clean up the group even if communicate already reaped the leader.
    try:
        os.killpg(child.pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
    except PermissionError:
        # macOS can report EPERM for a group whose leader already
        # exited. Popen can still reap or stop our direct child.
        child.kill()
    child.wait()


def stalled(child):
    return TimeoutError(f"Evaluation runner stopped {child.args[0]} after {RUNNER_SECONDS} seconds")


def run(argv, *, cwd, env=None, input=None):
    """Watch the whole child, including shutdown, and collect its final result once."""
    with subprocess.Popen(argv, cwd=cwd, env=env, start_new_session=True,
                          stdin=subprocess.PIPE if input is not None else subprocess.DEVNULL,
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                          text=True, errors="replace") as child:
        try:
            stdout, stderr = child.communicate(input, timeout=RUNNER_SECONDS)
            return subprocess.CompletedProcess(argv, child.returncode, stdout, stderr)
        except subprocess.TimeoutExpired as exc:
            raise stalled(child) from exc
        finally:
            stop_group(child)


@contextmanager
def service(argv, listening):
    """Supervise startup, then leave the running service to its supervised clients."""
    with subprocess.Popen(argv, start_new_session=True, stdin=subprocess.DEVNULL,
                          stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
                          text=True, errors="replace") as child:
        ready = Future()

        def drain():
            # Continue reading after startup so diagnostics cannot fill the pipe.
            tail = deque(maxlen=5)
            try:
                for line in child.stderr:
                    if ready.done():
                        continue
                    if line.strip() == listening:
                        ready.set_result(None)
                    else:
                        tail.append(line.rstrip()[-256:])
            finally:
                if not ready.done():
                    detail = "\n".join(tail)
                    ready.set_exception(RuntimeError(f"Server did not report {listening}\n{detail}"))

        reader = Thread(target=drain)
        reader.start()
        try:
            try:
                ready.result(timeout=RUNNER_SECONDS)
            except WorkerTimeout as exc:
                raise stalled(child) from exc
            yield
        finally:
            stop_group(child)
            reader.join()
