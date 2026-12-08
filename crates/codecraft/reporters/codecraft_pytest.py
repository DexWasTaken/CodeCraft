"""Tells CodeCraft how tests go: one line of JSON for everything that happens. It comes with CodeCraft, and is
only loaded for tests that were started from there. It changes nothing about the tests."""

import io
import json
import os

import pytest

# Longer text loses its middle.
MOST = 150_000


def pytest_configure(config):
    config.pluginmanager.register(Place(), "codecraft-place")
    only = os.environ.get("CODECRAFT_ONLY")
    if only:
        config.pluginmanager.register(Only(only), "codecraft-only")
    # With pytest-xdist, only the process that starts the others knows about all tests.
    to = os.environ.get("CODECRAFT_RESULTS")
    if to and not hasattr(config, "workerinput"):
        config.pluginmanager.register(Reporter(config, to), "codecraft-reporter")


def same(path):
    return os.path.normcase(os.path.abspath(str(path)))


def file_of(item):
    return getattr(item, "path", None) or item.fspath


class Place:
    """Adds the line of the test file where a test failed to its report."""

    @pytest.hookimpl(hookwrapper=True)
    def pytest_runtest_makereport(self, item, call):
        outcome = yield
        if call.excinfo is None:
            return
        try:
            file = same(file_of(item))
            lines = [e.lineno + 1 for e in call.excinfo.traceback if same(e.path) == file]
            if lines:
                outcome.get_result().codecraft_place = [str(file_of(item)), lines[-1]]
        except Exception:
            # Without a place, CodeCraft goes to the test itself.
            pass


class Only:
    """Leaves out all tests but the ones in a list."""

    def __init__(self, path):
        with open(path, encoding="utf-8") as file:
            self.tests = {(same(test[0]), test[1]) for test in json.load(file)}

    @pytest.hookimpl(tryfirst=True)
    def pytest_collection_modifyitems(self, config, items):
        keep, drop = [], []
        for item in items:
            name = item.nodeid.partition("::")[2]
            # An empty name is for a whole file.
            file = same(file_of(item))
            wanted = (file, name) in self.tests or (file, "") in self.tests
            (keep if wanted else drop).append(item)
        if drop:
            config.hook.pytest_deselected(items=drop)
            items[:] = keep


class Reporter:
    def __init__(self, config, to):
        self.file = open(to, "a", encoding="utf-8")
        self.reports = {}
        self.send(kind="begin", root=str(getattr(config, "rootpath", None) or config.rootdir))

    def send(self, **event):
        self.file.write(json.dumps(event) + "\n")
        self.file.flush()

    def pytest_unconfigure(self):
        self.file.close()

    def pytest_collectreport(self, report):
        if report.failed:
            self.send(kind="done", id=report.nodeid, how="failed", time=0, text=cut(trace(report)), place=crash(report))

    def pytest_collection_finish(self, session):
        tests = [[item.nodeid, item.location[1] or 0] for item in session.items]
        self.send(kind="found", tests=tests)

    def pytest_runtest_logstart(self, nodeid, location):
        self.reports[nodeid] = []
        self.send(kind="start", id=nodeid, line=location[1] or 0)

    def pytest_runtest_logreport(self, report):
        self.reports.setdefault(report.nodeid, []).append(report)

    def pytest_runtest_logfinish(self, nodeid):
        reports = self.reports.pop(nodeid, [])
        # A plugin can run a test again after it failed. Only the last time counts.
        for i, report in enumerate(reports):
            if report.outcome == "rerun":
                reports = reports[i + 1 :] or reports
        if not reports:
            return
        bad = [r for r in reports if r.failed]
        skipped = [r for r in reports if r.skipped]
        how = "failed" if bad else "skipped" if skipped else "passed"
        parts = [trace(r) for r in bad] or [reason(r) for r in skipped]
        # The last report has what was caught in all of them.
        for name, text in reports[-1].sections:
            parts.append("\x1b[2m%s\x1b[0m\n%s" % (name, text.rstrip("\n")))
        place = next((p for p in map(crash, bad) if p), None)
        time = sum(getattr(r, "duration", 0) for r in reports)
        self.send(kind="done", id=nodeid, how=how, time=time, text=cut("\n\n".join(p for p in parts if p)), place=place)


def trace(report):
    """What went wrong, with colours when this version of pytest can do that."""
    if hasattr(report.longrepr, "toterminal"):
        try:
            from _pytest._io import TerminalWriter

            text = io.StringIO()
            writer = TerminalWriter(text)
            writer.hasmarkup = True
            writer.fullwidth = 60
            report.longrepr.toterminal(writer)
            return text.getvalue().strip("\n")
        except Exception:
            pass
    return report.longreprtext.strip("\n")


def reason(report):
    if hasattr(report, "wasxfail"):
        return "Failed, as expected. " + report.wasxfail if report.wasxfail else "Failed, as expected."
    if isinstance(report.longrepr, tuple):
        return str(report.longrepr[2])
    return report.longreprtext


def crash(report):
    """The file and line where it went wrong."""
    place = getattr(report, "codecraft_place", None)
    at = getattr(report.longrepr, "reprcrash", None)
    if place is None and at is not None:
        place = [str(at.path), at.lineno]
    return place


def cut(text):
    if len(text) <= MOST:
        return text
    half = MOST // 2
    return "%s\n\n… %d characters left out …\n\n%s" % (text[:half], len(text) - MOST, text[-half:])
