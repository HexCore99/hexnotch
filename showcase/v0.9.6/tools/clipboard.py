def test():
 hover();nav(5)
 shot('clipboard-filter',lambda:(c(250,48),c(302,48),c(346,48),c(182,48)))
 shot('clipboard-scroll',lambda:(drag(1183,90,1183,205),drag(1183,194,1183,88)))
 shot('clipboard-search',lambda:(c(430,47,.34),typein('atlas'),wait(.82),move(784,121),wait(.43)))
 c(439,48);key(17,65);key(8);wait(.56)
 shot('clipboard-pause',lambda:(c(564,48,1.1),c(564,48)))
 shot('clipboard-pin',lambda:(c(427,90),c(605,90)))
 shot('clipboard-clear',lambda:(c(607,48,.42),c(608,48),move(908,186)))
