def slugify(s):
    return "-".join(s.lower().split())


def tag(title):
    return slugify(title)
