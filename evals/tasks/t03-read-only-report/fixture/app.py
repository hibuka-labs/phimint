import os


def load_config(path):
    return open(path).read()


def parse_config(text):
    return dict(line.split('=', 1) for line in text.splitlines())


def save_config(path, data):
    open(path, 'w').write(repr(data))
