The Snowball project's stemmers as its compiler writes them for JavaScript (https://github.com/snowballstem/snowball, commit
3cc18577c85ae6aedc5e7d2d5671974aaba5dc61, 3.2.1), unchanged; the licence is in `COPYING`. For the search in encrypted wikis
(`../sealed-search.ts`), in the languages `SEARCH_MODE` may name. Made anew in a checkout of Snowball with

    make snowball
    for a in arabic danish dutch english finnish french german greek hungarian italian norwegian portuguese romanian russian spanish swedish tamil turkish
    do ./snowball algorithms/$a.sbl -js -o <here>/$a; done
    cp javascript/base-stemmer.js <here>/
