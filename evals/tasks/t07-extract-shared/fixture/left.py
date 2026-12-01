def slugify(s):
    return "-".join(s.lower().split())


def render(title):
    return slugify(title)
