#!/bin/sh
python3 -c "from calc import add; assert add(2, 3) == 5, 'add is wrong'; print('PASS')"
